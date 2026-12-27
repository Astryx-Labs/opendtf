//! Printer profiles: what differs between printers that OpenDTF drives with
//! the same code, as data (TOML). A profile only sets values; the backend
//! (the code for that controller board) does all the driving and enforces
//! every safety rule. Each value is checked against hard limits the backend
//! declares, so a profile can't make a printer move or pump unsafely.
//!
//! Built-in profiles live in `profiles/` at the repository root and are
//! compiled in. A profile file loaded by the user is always Alpha.
//! See `docs/PRINTER-PROFILES.md` for the format and how to add a printer.

use std::sync::{OnceLock, RwLock};

use serde::Deserialize;

use crate::motion::{Profile as Move, TRAVEL_CEILING, X_STEPS_PER_COUNT};
use crate::pass::{PRINT_DIVIDERS, PrintSpeed};

/// The built-in profiles, in the order they're offered.
const BUILT_IN: [&str; 2] = [
    include_str!("../../../profiles/lancelot-m1630-pro.toml"),
    include_str!("../../../profiles/lancelot-m1630.toml"),
];

/// How far a profile is tested.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    /// Tested by the OpenDTF team on the real printer.
    #[serde(alias = "tested")]
    Stable,
    /// Tried by the printer's owner (start-up, Measure…, clean, prints),
    /// with support bundles reviewed by the team; not tested by the team.
    #[serde(alias = "community")]
    Beta,
    /// Values from a capture or a draft, not yet tried on the real printer.
    #[serde(alias = "experimental")]
    Alpha,
}

impl Status {
    pub const fn label(self) -> &'static str {
        match self {
            Status::Stable => "Stable",
            Status::Beta => "Beta",
            Status::Alpha => "Alpha",
        }
    }
}

/// How the power flush runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Flush {
    /// A capped pump run, a soak, then the head clean (the M1630 Pro).
    SoakThenClean,
    /// One capped pump run (the original M1630, as Wellprint flushes it).
    CappedRun,
}

/// A printer profile, as read from its TOML file.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProfileFile {
    pub printer: PrinterSection,
    #[serde(default)]
    pub head: HeadSection,
    pub pump: Option<PumpSection>,
    pub motion: Option<MotionSection>,
    pub carriage: Option<CarriageSection>,
    #[serde(default)]
    pub cutter: CutterSection,
    #[serde(default)]
    pub color: ColorSection,
    #[serde(default)]
    pub text: TextSection,
}

/// `[color]`: the built-in color model used when no printer profile
/// package is loaded.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ColorSection {
    /// `"m1630-pro"` (the default) or `"m1630-original"`.
    pub builtin: Option<String>,
}

/// Which of OpenDTF's fitted built-in color models a printer uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ColorBuiltin {
    /// Fitted to the M1630 Pro's profile package.
    #[default]
    M1630Pro,
    /// Fitted to the original M1630's Colorbox equipment profile.
    M1630Original,
}

impl ColorBuiltin {
    pub fn key(self) -> &'static str {
        match self {
            ColorBuiltin::M1630Pro => "m1630-pro",
            ColorBuiltin::M1630Original => "m1630-original",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "m1630-pro" => Some(ColorBuiltin::M1630Pro),
            "m1630-original" => Some(ColorBuiltin::M1630Original),
            _ => None,
        }
    }

    /// How the Color section names it.
    pub fn label(self) -> &'static str {
        match self {
            ColorBuiltin::M1630Pro => "Built-in M1630 Pro profile",
            ColorBuiltin::M1630Original => "Built-in M1630 profile",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrinterSection {
    /// Stable id (settings files, logs): lowercase letters, digits, `-`.
    pub id: String,
    /// Full name ("Lancelot M1630 Pro").
    pub name: String,
    /// Short name for the printer button ("M1630 Pro"); the name if absent.
    pub short_name: Option<String>,
    pub status: Status,
    /// The board family's code in OpenDTF, e.g. `wly-fx3`.
    pub backend: String,
    /// USB vendor:product, hex (`04b4:00f1`).
    pub usb: String,
    pub version: String,
    #[serde(default)]
    pub tested_by: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HeadSection {
    #[serde(default = "head_model")]
    pub model: String,
    #[serde(default = "head_layout")]
    pub layout: Vec<String>,
}

fn head_model() -> String {
    "XP600".into()
}

fn head_layout() -> Vec<String> {
    ["K", "C", "M", "Y", "W", "W"].map(String::from).to_vec()
}

impl Default for HeadSection {
    fn default() -> Self {
        Self {
            model: head_model(),
            layout: head_layout(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PumpSection {
    /// `0x401E` bit that runs the cap pump (`0x00` always stops it).
    pub bit: u8,
    pub clean_pulse_ms: u64,
    pub clean_drain_ms: u64,
    pub clean_mic_ms: u64,
    /// The drain after the clean; `0` = none.
    #[serde(default)]
    pub clean_final_drain_ms: u64,
    pub flush: Flush,
    pub flush_pump_ms: u64,
    /// The soak of a soak-then-clean flush.
    #[serde(default)]
    pub flush_soak_ms: u64,
    pub load_ink_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MotionSection {
    /// `["high", "medium", "low"]` (the backend's decoded print moves) or
    /// `["one"]` with this printer's own `print_table` and `print_divider`.
    pub speeds: Vec<String>,
    pub print_table: Option<u16>,
    pub print_divider: Option<u32>,
    /// Pre-roll and run-out of a print move, encoder counts.
    pub overrun: i32,
    /// The fast return move of one-way printing (else the slow profile).
    #[serde(default)]
    pub fast_return: bool,
    #[serde(default = "settle_max")]
    pub settle_max_ms: u64,
}

fn settle_max() -> u64 {
    2_000
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CarriageSection {
    /// Carriage travel until measured, encoder counts.
    pub travel_default: i32,
    /// Default print start from home, mm.
    pub print_start_mm: f32,
    /// Encoder counts added to the print origin the print start gives, so a
    /// print start lands where the vendor software's does (the original
    /// M1630's Wellprint fires column 0 at 3 328 for its 92 mm: 720 counts
    /// further out than 92 mm alone). 0 if absent.
    #[serde(default)]
    pub origin_offset_counts: i32,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CutterSection {
    #[serde(default)]
    pub present: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TextSection {
    /// One line on where the profile stands (shown with its status).
    pub status: Option<String>,
    pub motion: Option<String>,
    pub pump: Option<String>,
    pub cutter: Option<String>,
}

/// A backend: the code for one controller board family, and the limits any
/// profile on it must stay within.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Backend {
    pub id: &'static str,
    pub name: &'static str,
    /// `0x401E` bits a profile may use for its pump.
    pub pump_bits: &'static [u8],
    /// Longest single pump run, ms (the driver refuses longer).
    pub pump_max_run_ms: u64,
    /// Total pump time of one clean, ms.
    pub pump_max_clean_ms: u64,
    /// Total pump time of a power flush, ms.
    pub pump_max_flush_ms: u64,
    /// Print-move table length, steps.
    pub table_range: (u16, u16),
    /// Print-move divider.
    pub divider_range: (u32, u32),
    pub overrun_range: (i32, i32),
    pub travel_range: (i32, i32),
    pub print_start_range: (f32, f32),
    /// [`CarriageSection::origin_offset_counts`].
    pub origin_offset_range: (i32, i32),
    pub settle_max_ms: u64,
    pub has_cutter: bool,
}

/// The WLY / Cypress FX3 board (04b4:00f1) in both Lancelot M1630 models.
pub const WLY_FX3: Backend = Backend {
    id: "wly-fx3",
    name: "WLY / Cypress FX3 board",
    pump_bits: &[0x02, 0x08],
    pump_max_run_ms: 8_100,
    pump_max_clean_ms: 20_000,
    pump_max_flush_ms: 24_000,
    table_range: (800, 4_000),
    divider_range: (8_000_000, 40_000_000),
    overrun_range: (500, 2_500),
    travel_range: (10_000, TRAVEL_CEILING),
    print_start_range: (50.0, 150.0),
    origin_offset_range: (0, 1_500),
    settle_max_ms: 5_000,
    has_cutter: true,
};

/// Every backend OpenDTF has (a profile names one of these).
pub const BACKENDS: [Backend; 1] = [WLY_FX3];

pub fn backend(id: &str) -> Option<&'static Backend> {
    BACKENDS.iter().find(|b| b.id == id)
}

/// Every `0x401E` pump bit any backend allows (the "pump off" check).
pub const ANY_PUMP_BITS: u8 = 0x02 | 0x08;

/// A finding of the check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Note {
    Ok(String),
    Warn(String),
    Error(String),
}

/// A checked, usable profile.
#[derive(Debug, Clone, PartialEq)]
pub struct Printer {
    /// Stable key: the id for a built-in, `file:<id>` for a loaded file.
    pub key: String,
    pub id: String,
    pub name: String,
    pub short_name: String,
    pub status: Status,
    pub backend: &'static Backend,
    pub usb: (u16, u16),
    pub version: String,
    pub tested_by: String,
    /// Built in (`None`) or the file it was loaded from.
    pub source: Option<String>,
    pub head_model: String,
    pub head_layout: Vec<String>,
    pub pump: PumpSection,
    pub speeds: bool,
    pub print_move: Option<Move>,
    pub overrun: i32,
    pub fast_return: bool,
    pub settle_max_ms: u64,
    pub travel_default: i32,
    pub print_start_mm: f32,
    /// Added to every print origin (both directions), encoder counts.
    pub origin_offset_counts: i32,
    pub cutter: bool,
    /// The built-in color model without a profile package.
    pub color_builtin: ColorBuiltin,
    /// `[text] status`: where the profile stands, in one line.
    pub status_text: Option<String>,
    pub motion_text: String,
    pub pump_text: String,
    pub cutter_text: String,
    /// Warnings from the check (kept as notes).
    pub warnings: Vec<String>,
}

impl Printer {
    /// The print move at `speed`.
    pub fn print_profile(&self, speed: PrintSpeed) -> Move {
        self.print_move.unwrap_or_else(|| speed.print_profile())
    }

    /// Whether `(table, divider)` is one of this printer's print moves.
    pub fn is_print_profile(&self, table: u16, divider: u32) -> bool {
        match self.print_move {
            Some(m) => table == m.table_len && divider == m.divider,
            None => table == 1600 && PrintSpeed::from_divider(divider).is_some(),
        }
    }
}

/// Parse and check a profile. `Err` holds every note when any is an error;
/// `Ok` holds the printer and every note (✓ and !).
pub fn check(text: &str, source: Option<&str>) -> Result<(Printer, Vec<Note>), Vec<Note>> {
    let file: ProfileFile = match toml::from_str(text) {
        Ok(f) => f,
        Err(e) => {
            let msg = e.to_string();
            let first = msg.lines().next().unwrap_or("").trim().to_string();
            return Err(vec![Note::Error(format!("not a valid profile: {first}"))]);
        }
    };
    let mut notes = Vec::new();
    let p = &file.printer;

    // Identity.
    let id_ok = !p.id.is_empty()
        && p.id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if !id_ok {
        err(
            &mut notes,
            format!("printer.id {:?}: use lowercase letters, digits and -", p.id),
        );
    }
    if p.name.trim().is_empty() {
        err(&mut notes, "printer.name is empty".into());
    }
    let Some(be) = backend(&p.backend) else {
        err(
            &mut notes,
            format!(
                "backend {:?} isn't in OpenDTF (it has: {}, {SYSTEM_BACKEND})",
                p.backend,
                BACKENDS.map(|b| b.id).join(", ")
            ),
        );
        return Err(notes);
    };
    let usb = parse_usb(&p.usb);
    match usb {
        Some(_) => notes.push(Note::Ok(format!("backend {} found; usb {}", be.id, p.usb))),
        None => err(
            &mut notes,
            format!("printer.usb {:?}: use vendor:product in hex", p.usb),
        ),
    }

    // Pump.
    let pump = match &file.pump {
        Some(pump) => {
            let mut ok = true;
            if !be.pump_bits.contains(&pump.bit) {
                ok = false;
                err(
                    &mut notes,
                    format!(
                        "pump.bit {:#04x} isn't a pump bit on {} (allowed: {})",
                        pump.bit,
                        be.id,
                        be.pump_bits
                            .iter()
                            .map(|b| format!("{b:#04x}"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                );
            }
            let runs = [
                ("clean_pulse_ms", pump.clean_pulse_ms),
                ("clean_drain_ms", pump.clean_drain_ms),
                ("clean_mic_ms", pump.clean_mic_ms),
                ("clean_final_drain_ms", pump.clean_final_drain_ms),
                ("flush_pump_ms", pump.flush_pump_ms),
                ("load_ink_ms", pump.load_ink_ms),
            ];
            for (name, ms) in runs {
                if ms > be.pump_max_run_ms {
                    ok = false;
                    err(
                        &mut notes,
                        format!(
                            "pump.{name} {ms} ms is over the {} ms limit of one pump run",
                            be.pump_max_run_ms
                        ),
                    );
                }
            }
            for (name, ms) in [
                ("clean_pulse_ms", pump.clean_pulse_ms),
                ("clean_drain_ms", pump.clean_drain_ms),
                ("clean_mic_ms", pump.clean_mic_ms),
                ("flush_pump_ms", pump.flush_pump_ms),
                ("load_ink_ms", pump.load_ink_ms),
            ] {
                if ms == 0 {
                    ok = false;
                    err(&mut notes, format!("pump.{name} is 0"));
                }
            }
            let clean = pump.clean_pulse_ms
                + pump.clean_drain_ms
                + pump.clean_mic_ms
                + pump.clean_final_drain_ms;
            if clean > be.pump_max_clean_ms {
                ok = false;
                err(
                    &mut notes,
                    format!(
                        "a head clean pumps {clean} ms, over the {} ms limit",
                        be.pump_max_clean_ms
                    ),
                );
            }
            let flush = match pump.flush {
                Flush::SoakThenClean => pump.flush_pump_ms + clean,
                Flush::CappedRun => pump.flush_pump_ms,
            };
            if flush > be.pump_max_flush_ms {
                ok = false;
                err(
                    &mut notes,
                    format!(
                        "a power flush pumps {flush} ms, over the {} ms limit",
                        be.pump_max_flush_ms
                    ),
                );
            }
            if pump.flush == Flush::SoakThenClean && pump.flush_soak_ms == 0 {
                ok = false;
                err(
                    &mut notes,
                    "pump.flush_soak_ms is 0 for a soak-then-clean flush".into(),
                );
            }
            if pump.flush_soak_ms > 30_000 {
                ok = false;
                err(
                    &mut notes,
                    format!("pump.flush_soak_ms {} ms is over 30 s", pump.flush_soak_ms),
                );
            }
            if ok {
                notes.push(Note::Ok(format!(
                    "pump bit {:#04x} allowed; every run ≤ {} ms",
                    pump.bit, be.pump_max_run_ms
                )));
            }
            Some(pump.clone())
        }
        None => {
            err(
                &mut notes,
                "no [pump] section: OpenDTF can't clean or flush without it".into(),
            );
            None
        }
    };

    // Motion (missing: the backend's slowest print move, one speed).
    let mut warnings = Vec::new();
    let (speeds, print_move, overrun, fast_return, settle) = match &file.motion {
        Some(m) => {
            let mut ok = true;
            let three = m.speeds == ["high", "medium", "low"];
            let one = m.speeds == ["one"];
            if !three && !one {
                ok = false;
                err(
                    &mut notes,
                    format!(
                        "motion.speeds {:?}: use [\"high\", \"medium\", \"low\"] or [\"one\"]",
                        m.speeds
                    ),
                );
            }
            let mv = match (m.print_table, m.print_divider) {
                (Some(t), Some(d)) => Some(Move {
                    table_len: t,
                    divider: d,
                }),
                (None, None) => None,
                _ => {
                    ok = false;
                    err(
                        &mut notes,
                        "motion.print_table and motion.print_divider go together".into(),
                    );
                    None
                }
            };
            if three && mv.is_some() {
                ok = false;
                err(
                    &mut notes,
                    "three speeds use the backend's print moves: leave print_table and \
                     print_divider out"
                        .into(),
                );
            }
            if one && mv.is_none() && ok {
                ok = false;
                err(
                    &mut notes,
                    "one speed needs this printer's print_table and print_divider".into(),
                );
            }
            if let Some(mv) = mv {
                if !(be.table_range.0..=be.table_range.1).contains(&mv.table_len) {
                    ok = false;
                    err(
                        &mut notes,
                        format!(
                            "motion.print_table {} is outside {}..={}",
                            mv.table_len, be.table_range.0, be.table_range.1
                        ),
                    );
                }
                if !(be.divider_range.0..=be.divider_range.1).contains(&mv.divider) {
                    ok = false;
                    err(
                        &mut notes,
                        format!(
                            "motion.print_divider {} is outside {}..={}",
                            mv.divider, be.divider_range.0, be.divider_range.1
                        ),
                    );
                }
            }
            if !(be.overrun_range.0..=be.overrun_range.1).contains(&m.overrun) {
                ok = false;
                err(
                    &mut notes,
                    format!(
                        "motion.overrun {} is outside {}..={}",
                        m.overrun, be.overrun_range.0, be.overrun_range.1
                    ),
                );
            }
            // The print move's ramp must fit inside the overrun.
            let table = mv.map(|m| m.table_len).unwrap_or(1600);
            let ramp = (table as f64 / X_STEPS_PER_COUNT).ceil() as i32;
            if ramp > m.overrun + 5 {
                ok = false;
                err(
                    &mut notes,
                    format!(
                        "motion.overrun {} is shorter than the print move's ramp ({ramp} counts)",
                        m.overrun
                    ),
                );
            }
            if m.settle_max_ms > be.settle_max_ms {
                ok = false;
                err(
                    &mut notes,
                    format!(
                        "motion.settle_max_ms {} is over {}",
                        m.settle_max_ms, be.settle_max_ms
                    ),
                );
            }
            if ok {
                notes.push(Note::Ok(
                    "motion within limits; the overrun covers the print move's ramp".into(),
                ));
            }
            if one {
                warnings.push("one print speed: High / Medium / Low aren't offered".into());
            }
            (three, mv, m.overrun, m.fast_return, m.settle_max_ms)
        }
        None => {
            warnings
                .push("no [motion] section: the backend's slowest print move, one speed".into());
            let slow = Move {
                table_len: 1600,
                divider: PRINT_DIVIDERS[2],
            };
            (false, Some(slow), 1_700, false, settle_max())
        }
    };

    // Carriage (missing: a short travel until measured).
    let (travel, start, origin_offset) = match &file.carriage {
        Some(c) => {
            let mut ok = true;
            if !(be.travel_range.0..=be.travel_range.1).contains(&c.travel_default) {
                ok = false;
                err(
                    &mut notes,
                    format!(
                        "carriage.travel_default {} is outside {}..={} (the travel ceiling)",
                        c.travel_default, be.travel_range.0, be.travel_range.1
                    ),
                );
            }
            if !(be.print_start_range.0..=be.print_start_range.1).contains(&c.print_start_mm) {
                ok = false;
                err(
                    &mut notes,
                    format!(
                        "carriage.print_start_mm {} is outside {}..={}",
                        c.print_start_mm, be.print_start_range.0, be.print_start_range.1
                    ),
                );
            }
            let (lo, hi) = be.origin_offset_range;
            if !(lo..=hi).contains(&c.origin_offset_counts) {
                ok = false;
                err(
                    &mut notes,
                    format!(
                        "carriage.origin_offset_counts {} is outside {lo}..={hi}",
                        c.origin_offset_counts
                    ),
                );
            }
            let ramp_room = c.travel_default - overrun;
            if ok && ramp_room < 8_000 {
                ok = false;
                err(
                    &mut notes,
                    format!("the overrun ({overrun}) leaves only {ramp_room} counts of the travel"),
                );
            }
            // The widest art at the default print start: the home-ward
            // pre-roll (origin + offset + the fire bias + overrun past the
            // art's right edge) must stay within the travel, with room for at
            // least 4 in of art.
            let origin =
                crate::pass::margin_mm_to_origin(c.print_start_mm as f64) + c.origin_offset_counts;
            let width = c.travel_default
                - origin
                - crate::pass::PrintSpeed::High.home_fire_bias()
                - overrun;
            if ok && width < 4 * 720 {
                ok = false;
                err(
                    &mut notes,
                    format!(
                        "the print start, origin offset and overrun leave only {width} counts \
                         ({:.1} in) of printable width",
                        width as f32 / 720.0
                    ),
                );
            }
            if ok {
                notes.push(Note::Ok(format!(
                    "travel {} within the ceiling {}; the overrun fits",
                    c.travel_default, TRAVEL_CEILING
                )));
            }
            (c.travel_default, c.print_start_mm, c.origin_offset_counts)
        }
        None => {
            warnings.push(
                "no [carriage] section: travel 12,000 counts until measured (Settings › \
                 Calibration › Measure…), print start 105 mm"
                    .into(),
            );
            (12_000, 105.0, 0)
        }
    };

    // Built-in color.
    let color_builtin = match file.color.builtin.as_deref() {
        None => ColorBuiltin::default(),
        Some(k) => match ColorBuiltin::parse(k) {
            Some(c) => c,
            None => {
                err(
                    &mut notes,
                    format!("color.builtin {k:?}: use \"m1630-pro\" or \"m1630-original\""),
                );
                ColorBuiltin::default()
            }
        },
    };

    // Cutter.
    let cutter = file.cutter.present && be.has_cutter;
    if !file.cutter.present {
        warnings.push("cutter not present: auto-cut stays off".into());
    } else if !be.has_cutter {
        warnings.push(format!("{} drives no cutter: auto-cut stays off", be.id));
    }

    notes.push(Note::Ok(
        "no flash writes and no raw commands (a profile can't hold them)".into(),
    ));
    for w in &warnings {
        notes.push(Note::Warn(w.clone()));
    }
    if notes.iter().any(|n| matches!(n, Note::Error(_))) {
        return Err(notes);
    }
    let pump = pump.expect("checked above");
    let short = p.short_name.clone().unwrap_or_else(|| p.name.clone());
    let printer = Printer {
        key: match source {
            None => p.id.clone(),
            Some(_) => format!("file:{}", p.id),
        },
        id: p.id.clone(),
        name: p.name.clone(),
        short_name: short,
        status: p.status,
        backend: be,
        usb: usb.expect("checked above"),
        version: p.version.clone(),
        tested_by: p.tested_by.clone(),
        source: source.map(str::to_string),
        head_model: file.head.model.clone(),
        head_layout: file.head.layout.clone(),
        status_text: file.text.status.clone(),
        motion_text: file.text.motion.clone().unwrap_or_else(|| {
            if speeds {
                "High / Medium / Low".into()
            } else {
                "One speed".into()
            }
        }),
        pump_text: file
            .text
            .pump
            .clone()
            .unwrap_or_else(|| format!("Pump bit {:#04x}", pump.bit)),
        cutter_text: file.text.cutter.clone().unwrap_or_else(|| {
            if cutter {
                "Automatic cutter".into()
            } else {
                "Off (cut by hand)".into()
            }
        }),
        pump,
        speeds,
        print_move,
        overrun,
        fast_return,
        settle_max_ms: settle,
        travel_default: travel,
        print_start_mm: start,
        origin_offset_counts: origin_offset,
        cutter,
        color_builtin,
        warnings,
    };
    Ok((printer, notes))
}

fn err(notes: &mut Vec<Note>, m: String) {
    notes.push(Note::Error(m));
}

fn parse_usb(s: &str) -> Option<(u16, u16)> {
    let (v, p) = s.split_once(':')?;
    Some((
        u16::from_str_radix(v, 16).ok()?,
        u16::from_str_radix(p, 16).ok()?,
    ))
}

/// The built-in profiles, checked once (a bad one is a build bug: the tests
/// check every built-in).
pub fn built_in() -> &'static [Printer] {
    static P: OnceLock<Vec<Printer>> = OnceLock::new();
    P.get_or_init(|| {
        BUILT_IN
            .iter()
            .map(|t| match check(t, None) {
                Ok((p, _)) => p,
                Err(n) => panic!("a built-in printer profile fails its check: {n:?}"),
            })
            .collect()
    })
}

/// Profiles loaded from files this session (each one leaked: a handful at
/// most, kept for the program's life so [`PrinterRef`]s stay valid).
fn loaded() -> &'static RwLock<Vec<&'static Printer>> {
    static L: OnceLock<RwLock<Vec<&'static Printer>>> = OnceLock::new();
    L.get_or_init(|| RwLock::new(Vec::new()))
}

/// Load a profile file: checked like a built-in, then always Alpha.
/// Loading the same id again replaces it. Returns its index among the loaded
/// profiles and the notes.
pub fn load(text: &str, source: &str) -> Result<(usize, Vec<Note>), Vec<Note>> {
    let (mut p, mut notes) = check(text, Some(source))?;
    if p.status != Status::Alpha {
        notes.push(Note::Warn(format!(
            "a loaded file is always Alpha (it says {})",
            p.status.label()
        )));
        p.status = Status::Alpha;
    }
    let leaked: &'static Printer = Box::leak(Box::new(p));
    let mut l = loaded().write().unwrap_or_else(|e| e.into_inner());
    let i = match l.iter().position(|q| q.id == leaked.id) {
        Some(i) => {
            l[i] = leaked;
            i
        }
        None => {
            l.push(leaked);
            l.len() - 1
        }
    };
    Ok((i, notes))
}

/// A loaded profile by index.
pub fn loaded_at(i: usize) -> Option<&'static Printer> {
    loaded()
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .get(i)
        .copied()
}

/// Every loaded profile, in load order.
pub fn loaded_all() -> Vec<&'static Printer> {
    loaded().read().unwrap_or_else(|e| e.into_inner()).clone()
}

// ── printers on the computer's own driver (the "system" backend) ───────

/// The backend id of printers OpenDTF drives through the computer's own
/// printer driver (any printer on this computer): no USB board, no
/// motion or pump of ours, so none of the board limits apply.
pub const SYSTEM_BACKEND: &str = "system";

/// The built-in system-printer profiles.
const SYSTEM_BUILT_IN: [&str; 1] = [include_str!("../../../profiles/system-printer.toml")];

/// Resolutions a system printer is rendered at, dpi.
pub const SYSTEM_DPI: [u32; 3] = [300, 600, 720];
/// The widest margin a system profile may ask for, inches.
pub const SYSTEM_MARGIN_MAX_IN: f32 = 1.0;

/// A system-printer profile, as read from its TOML file.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SystemProfileFile {
    pub printer: SystemPrinterSection,
    #[serde(default)]
    pub page: PageSection,
    #[serde(default)]
    pub text: SystemTextSection,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SystemPrinterSection {
    pub id: String,
    pub name: String,
    pub short_name: Option<String>,
    /// Read and ignored: printers on the computer's own driver have no
    /// Alpha / Beta / Stable status (that's for board profiles).
    #[serde(default)]
    pub status: Option<Status>,
    /// Always `system`.
    pub backend: String,
    pub version: String,
    #[serde(default)]
    pub tested_by: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PageSection {
    /// A paper key (`letter`, `a4`, `13x19`, `8x10in`; see [`crate::paper`]).
    #[serde(default = "page_paper")]
    pub paper: String,
    /// The edge the driver can't print, inches.
    #[serde(default = "page_margin")]
    pub margin_in: f32,
    #[serde(default = "page_dpi")]
    pub dpi: u32,
    /// Print mirrored (sublimation and other transfer paper).
    #[serde(default = "page_mirror")]
    pub mirror: bool,
    /// White ink: always `none` on a system printer.
    #[serde(default = "page_white")]
    pub white: String,
    /// An output ICC profile, relative to OpenDTF's settings folder.
    pub icc: Option<String>,
}

fn page_paper() -> String {
    "letter".into()
}
fn page_margin() -> f32 {
    0.12
}
fn page_dpi() -> u32 {
    300
}
fn page_mirror() -> bool {
    true
}
fn page_white() -> String {
    "none".into()
}

impl Default for PageSection {
    fn default() -> Self {
        Self {
            paper: page_paper(),
            margin_in: page_margin(),
            dpi: page_dpi(),
            mirror: page_mirror(),
            white: page_white(),
            icc: None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SystemTextSection {
    pub notes: Option<String>,
}

/// A checked system-printer profile.
#[derive(Debug, Clone, PartialEq)]
pub struct SystemPrinter {
    pub key: String,
    pub id: String,
    pub name: String,
    pub short_name: String,
    pub version: String,
    pub tested_by: String,
    pub source: Option<String>,
    pub paper: crate::paper::Paper,
    pub margin_in: f32,
    pub dpi: u32,
    pub mirror: bool,
    /// Relative to the settings folder.
    pub icc: Option<String>,
    pub notes_text: String,
    pub warnings: Vec<String>,
}

/// Check a system-printer profile.
pub fn check_system(
    text: &str,
    source: Option<&str>,
) -> Result<(SystemPrinter, Vec<Note>), Vec<Note>> {
    let file: SystemProfileFile = match toml::from_str(text) {
        Ok(f) => f,
        Err(e) => {
            let msg = e.to_string();
            let first = msg.lines().next().unwrap_or("").trim().to_string();
            return Err(vec![Note::Error(format!("not a valid profile: {first}"))]);
        }
    };
    let mut notes = Vec::new();
    let p = &file.printer;
    let id_ok = !p.id.is_empty()
        && p.id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if !id_ok {
        err(
            &mut notes,
            format!("printer.id {:?}: use lowercase letters, digits and -", p.id),
        );
    }
    if p.name.trim().is_empty() {
        err(&mut notes, "printer.name is empty".into());
    }
    if p.backend != SYSTEM_BACKEND {
        err(
            &mut notes,
            format!(
                "backend {:?}: a [page] profile is for backend \"system\"",
                p.backend
            ),
        );
    } else {
        notes.push(Note::Ok(
            "backend system: the computer's own printer driver (no USB board limits apply)".into(),
        ));
    }
    let pg = &file.page;
    let paper = crate::paper::Paper::parse(&pg.paper);
    match paper {
        Some(pp) => notes.push(Note::Ok(format!("paper {}", pp.label()))),
        None => err(
            &mut notes,
            format!(
                "page.paper {:?}: use letter, legal, tabloid, 13x19, a4, a3, a3plus or WxHin",
                pg.paper
            ),
        ),
    }
    if !(pg.margin_in.is_finite() && (0.0..=SYSTEM_MARGIN_MAX_IN).contains(&pg.margin_in)) {
        err(
            &mut notes,
            format!(
                "page.margin_in {}: 0 to {SYSTEM_MARGIN_MAX_IN} in",
                pg.margin_in
            ),
        );
    } else if let Some(pp) = paper {
        let (w, h) = pp.size_in();
        if 2.0 * pg.margin_in >= w.min(h) {
            err(&mut notes, "page.margin_in leaves no printable area".into());
        }
    }
    if SYSTEM_DPI.contains(&pg.dpi) {
        notes.push(Note::Ok(format!("{} dpi", pg.dpi)));
    } else {
        err(
            &mut notes,
            format!("page.dpi {}: use 300, 600 or 720", pg.dpi),
        );
    }
    if pg.white != "none" {
        err(
            &mut notes,
            format!(
                "page.white {:?}: a system printer has no white ink (use \"none\")",
                pg.white
            ),
        );
    }
    let mut warnings = Vec::new();
    if let Some(icc) = &pg.icc {
        let bad = icc.is_empty()
            || icc.starts_with('/')
            || icc.starts_with('\\')
            || icc.contains("..")
            || icc.chars().nth(1) == Some(':');
        if bad {
            err(
                &mut notes,
                format!("page.icc {icc:?}: a file name in OpenDTF's settings folder"),
            );
        } else {
            notes.push(Note::Ok(format!("output profile {icc}")));
        }
    } else {
        warnings.push("no output ICC profile: colors print as sRGB".to_string());
    }
    for w in &warnings {
        notes.push(Note::Warn(w.clone()));
    }
    if notes.iter().any(|n| matches!(n, Note::Error(_))) {
        return Err(notes);
    }
    Ok((
        SystemPrinter {
            key: match source {
                None => p.id.clone(),
                Some(_) => format!("file:{}", p.id),
            },
            id: p.id.clone(),
            name: p.name.clone(),
            short_name: p.short_name.clone().unwrap_or_else(|| p.name.clone()),
            version: p.version.clone(),
            tested_by: p.tested_by.clone(),
            source: source.map(str::to_string),
            paper: paper.expect("checked above"),
            margin_in: pg.margin_in,
            dpi: pg.dpi,
            mirror: pg.mirror,
            icc: pg.icc.clone(),
            notes_text: file.text.notes.clone().unwrap_or_default(),
            warnings,
        },
        notes,
    ))
}

/// The built-in system-printer profiles, checked once.
pub fn system_built_in() -> &'static [SystemPrinter] {
    static P: OnceLock<Vec<SystemPrinter>> = OnceLock::new();
    P.get_or_init(|| {
        SYSTEM_BUILT_IN
            .iter()
            .map(|t| match check_system(t, None) {
                Ok((p, _)) => p,
                Err(n) => panic!("a built-in system profile fails its check: {n:?}"),
            })
            .collect()
    })
}

/// A checked profile of either kind.
#[derive(Debug, Clone, PartialEq)]
pub enum AnyPrinter {
    /// A printer on a USB board OpenDTF drives itself.
    Board(Printer),
    /// A printer on the computer's own driver.
    System(SystemPrinter),
}

impl AnyPrinter {
    /// A board profile's status; printers on the computer's own driver
    /// have none.
    pub fn status(&self) -> Option<Status> {
        match self {
            AnyPrinter::Board(p) => Some(p.status),
            AnyPrinter::System(_) => None,
        }
    }
    pub fn id(&self) -> &str {
        match self {
            AnyPrinter::Board(p) => &p.id,
            AnyPrinter::System(p) => &p.id,
        }
    }
}

/// Check a profile of either kind: `backend = "system"` profiles have a
/// `[page]` section; every other backend is a board profile.
pub fn check_any(text: &str, source: Option<&str>) -> Result<(AnyPrinter, Vec<Note>), Vec<Note>> {
    let backend = toml::from_str::<toml::Table>(text).ok().and_then(|t| {
        t.get("printer")
            .and_then(|p| p.get("backend"))
            .and_then(|b| b.as_str())
            .map(str::to_string)
    });
    if backend.as_deref() == Some(SYSTEM_BACKEND) {
        check_system(text, source).map(|(p, n)| (AnyPrinter::System(p), n))
    } else {
        check(text, source).map(|(p, n)| (AnyPrinter::Board(p), n))
    }
}

/// The check's lines, as `opendtf profile check` prints them.
pub fn report(notes: &[Note]) -> String {
    let mut out = String::new();
    for n in notes {
        let (mark, m) = match n {
            Note::Ok(m) => ("✓", m),
            Note::Warn(m) => ("!", m),
            Note::Error(m) => ("✕", m),
        };
        out.push_str(mark);
        out.push(' ');
        out.push_str(m);
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRO: &str = BUILT_IN[0];
    const ORIG: &str = BUILT_IN[1];

    fn with(text: &str, from: &str, to: &str) -> String {
        assert!(text.contains(from), "{from}");
        text.replacen(from, to, 1)
    }

    fn errors(text: &str) -> Vec<String> {
        match check(text, None) {
            Ok(_) => vec![],
            Err(n) => n
                .into_iter()
                .filter_map(|n| match n {
                    Note::Error(m) => Some(m),
                    _ => None,
                })
                .collect(),
        }
    }

    #[test]
    fn the_built_ins_pass_and_hold_todays_values() {
        let b = built_in();
        assert_eq!(b.len(), 2);
        let pro = &b[0];
        assert_eq!(
            (pro.key.as_str(), pro.short_name.as_str()),
            ("m1630-pro", "M1630 Pro")
        );
        assert_eq!(pro.status, Status::Stable);
        assert_eq!(pro.pump.bit, 0x02);
        assert!(pro.speeds && pro.cutter && pro.fast_return);
        assert_eq!(pro.overrun, crate::pass::OVERRUN);
        for s in PrintSpeed::ALL {
            assert_eq!(pro.print_profile(s), s.print_profile());
        }
        let o = &b[1];
        assert_eq!((o.key.as_str(), o.short_name.as_str()), ("m1630", "M1630"));
        assert_eq!(o.status, Status::Alpha);
        assert_eq!(o.pump.bit, 0x08);
        assert_eq!(o.pump.flush, Flush::CappedRun);
        assert_eq!(o.pump.clean_final_drain_ms, 0);
        assert!(!o.speeds && !o.cutter && !o.fast_return);
        assert_eq!(o.overrun, 1_700);
        assert_eq!(o.print_start_mm, 92.0);
        assert!(o.is_print_profile(3202, 22_717_570));
        assert!(pro.is_print_profile(1600, 16_058_228));
        assert!(!o.is_print_profile(1600, 16_058_228));
    }

    #[test]
    fn each_limit_refuses_the_profile() {
        let cases = [
            (with(PRO, "bit = 0x02", "bit = 0x10"), "isn't a pump bit"),
            (
                with(PRO, "clean_mic_ms = 8000", "clean_mic_ms = 9000"),
                "limit of one pump run",
            ),
            (
                with(
                    PRO,
                    "clean_final_drain_ms = 6000",
                    "clean_final_drain_ms = 8000",
                ),
                "a head clean pumps",
            ),
            (
                with(PRO, "load_ink_ms = 5000", "load_ink_ms = 0"),
                "load_ink_ms is 0",
            ),
            (
                with(PRO, "travel_default = 13600", "travel_default = 14200"),
                "travel ceiling",
            ),
            (
                with(PRO, "print_start_mm = 105", "print_start_mm = 300"),
                "print_start_mm",
            ),
            (
                with(PRO, "overrun = 850", "overrun = 100"),
                "motion.overrun 100",
            ),
            (
                with(ORIG, "overrun = 1700", "overrun = 1200"),
                "shorter than the print move's ramp",
            ),
            (
                with(ORIG, "print_divider = 22717570", "print_divider = 1000"),
                "print_divider 1000",
            ),
            (
                with(ORIG, "print_table = 3202", "print_table = 9000"),
                "print_table 9000",
            ),
            (
                with(PRO, "backend = \"wly-fx3\"", "backend = \"mystery\""),
                "isn't in OpenDTF",
            ),
            (
                with(PRO, "usb = \"04b4:00f1\"", "usb = \"cypress\""),
                "printer.usb",
            ),
            (
                with(PRO, "id = \"m1630-pro\"", "id = \"My Printer\""),
                "printer.id",
            ),
            (
                with(
                    PRO,
                    "speeds = [\"high\", \"medium\", \"low\"]",
                    "speeds = [\"turbo\"]",
                ),
                "motion.speeds",
            ),
            (
                with(PRO, "settle_max_ms = 2000", "settle_max_ms = 9000"),
                "settle_max_ms",
            ),
            (
                with(PRO, "[cutter]", "raw = \"40d0\"\n[cutter]"),
                "not a valid profile",
            ),
        ];
        for (text, want) in cases {
            let e = errors(&text);
            assert!(e.iter().any(|m| m.contains(want)), "{want}: {e:?}");
        }
        // No pump section at all.
        let i = PRO.find("[pump]").unwrap();
        let j = PRO.find("[motion]").unwrap();
        let nopump = format!("{}{}", &PRO[..i], &PRO[j..]);
        assert!(errors(&nopump).iter().any(|m| m.contains("no [pump]")));
    }

    #[test]
    fn missing_sections_fall_back_to_safe_values() {
        let i = ORIG.find("[motion]").unwrap();
        let j = ORIG.find("[cutter]").unwrap();
        let text = format!("{}{}", &ORIG[..i], &ORIG[j..]);
        let (p, notes) = check(&text, None).expect("still usable");
        assert!(!p.speeds && !p.fast_return && !p.cutter);
        assert_eq!(
            p.print_move.unwrap().divider,
            PRINT_DIVIDERS[2],
            "the slowest move"
        );
        assert_eq!(p.travel_default, 12_000, "a short travel until measured");
        assert!(
            notes
                .iter()
                .any(|n| matches!(n, Note::Warn(m) if m.contains("no [motion]")))
        );
        assert!(
            notes
                .iter()
                .any(|n| matches!(n, Note::Warn(m) if m.contains("no [carriage]")))
        );
    }

    #[test]
    fn a_loaded_file_is_always_alpha() {
        let text = with(PRO, "id = \"m1630-pro\"", "id = \"shop-test\"");
        let (i, notes) = load(&text, "/tmp/shop.toml").unwrap();
        let p = loaded_at(i).unwrap();
        assert_eq!(p.status, Status::Alpha);
        assert_eq!(p.key, "file:shop-test");
        assert_eq!(p.source.as_deref(), Some("/tmp/shop.toml"));
        assert!(
            notes
                .iter()
                .any(|n| matches!(n, Note::Warn(m) if m.contains("always Alpha")))
        );
        // Loading the same id again replaces it.
        let (j, _) = load(&text, "/tmp/shop2.toml").unwrap();
        assert_eq!(i, j);
        assert_eq!(
            loaded_at(j).unwrap().source.as_deref(),
            Some("/tmp/shop2.toml")
        );
    }

    /// Every profile in `profiles/` passes (so CI refuses a pull request
    /// with a profile that breaks a limit), and ids are unique.
    #[test]
    fn every_profile_in_the_repository_passes() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../profiles");
        let mut ids = std::collections::HashSet::new();
        let mut n = 0;
        for e in std::fs::read_dir(&dir).unwrap() {
            let f = e.unwrap().path();
            if f.extension().is_none_or(|x| x != "toml") {
                continue;
            }
            let text = std::fs::read_to_string(&f).unwrap();
            match check_any(&text, None) {
                Ok((p, _)) => {
                    let name = f.file_name().unwrap().to_string_lossy().to_string();
                    if name != "TEMPLATE.toml" {
                        assert!(ids.insert(p.id().to_string()), "duplicate id {}", p.id());
                    }
                }
                Err(notes) => panic!("{}:\n{}", f.display(), report(&notes)),
            }
            n += 1;
        }
        assert!(n >= 4, "{n} profiles");
    }

    #[test]
    fn each_m1630_names_its_built_in_color() {
        assert_eq!(
            check(ORIG, None).unwrap().0.color_builtin,
            ColorBuiltin::M1630Original
        );
        assert_eq!(
            check(PRO, None).unwrap().0.color_builtin,
            ColorBuiltin::M1630Pro
        );
        assert_eq!(
            check(ORIG, None).unwrap().0.status_text.as_deref(),
            Some(
                "It has printed on a real M1630, but print position, Measure… and color still \
                 need work."
            )
        );
        // Absent: the Pro's. Unknown: refused.
        let t = PRO.replace("[color]\nbuiltin = \"m1630-pro\"\n", "");
        assert_eq!(
            check(&t, None).unwrap().0.color_builtin,
            ColorBuiltin::M1630Pro
        );
        let e = errors(&with(PRO, "builtin = \"m1630-pro\"", "builtin = \"epson\""));
        assert!(e.iter().any(|m| m.contains("color.builtin")), "{e:?}");
    }

    /// The origin offset: 720 for the original M1630, 0 for the Pro,
    /// checked against its limits and the printable width it leaves.
    #[test]
    fn the_origin_offset_is_checked() {
        let (o, _) = check(ORIG, None).unwrap();
        assert_eq!(o.origin_offset_counts, 720);
        let (p, _) = check(PRO, None).unwrap();
        assert_eq!(p.origin_offset_counts, 0, "absent is 0");
        let e = errors(&with(
            ORIG,
            "origin_offset_counts = 720",
            "origin_offset_counts = 1600",
        ));
        assert!(
            e.iter().any(|m| m.contains("origin_offset_counts 1600")),
            "{e:?}"
        );
        let e = errors(&with(
            ORIG,
            "origin_offset_counts = 720",
            "origin_offset_counts = -5",
        ));
        assert!(
            e.iter().any(|m| m.contains("origin_offset_counts -5")),
            "{e:?}"
        );
        // An offset that, with the print start and overrun, leaves under 4 in.
        let t = with(ORIG, "print_start_mm = 92", "print_start_mm = 150");
        let t = with(
            &t,
            "origin_offset_counts = 720",
            "origin_offset_counts = 1500",
        );
        let t = with(&t, "travel_default = 13600", "travel_default = 10000");
        let e = errors(&t);
        assert!(e.iter().any(|m| m.contains("printable width")), "{e:?}");
    }

    const SUBLI: &str = SYSTEM_BUILT_IN[0];

    #[test]
    fn the_system_profile_checks_and_its_limits_refuse() {
        let (p, notes) = check_system(SUBLI, None).expect("built-in passes");
        // An old file that still says a status reads (and it's ignored).
        let old = SUBLI.replace(
            "backend = \"system\"",
            "status = \"alpha\"\nbackend = \"system\"",
        );
        assert!(check_system(&old, None).is_ok());
        assert_eq!(p.paper, crate::paper::Paper::Letter);
        assert!(!p.mirror && p.dpi == 300 && (p.margin_in - 0.12).abs() < 1e-6);
        assert!(
            report(&notes).contains("no output ICC profile"),
            "{}",
            report(&notes)
        );
        assert_eq!(system_built_in().len(), 1);
        let bad = |from: &str, to: &str| {
            let t = with(SUBLI, from, to);
            check_system(&t, None).expect_err(to)
        };
        assert!(report(&bad("dpi = 300", "dpi = 1200")).contains("page.dpi 1200"));
        assert!(report(&bad("white = \"none\"", "white = \"under\"")).contains("no white ink"));
        assert!(report(&bad("margin_in = 0.12", "margin_in = 2.5")).contains("page.margin_in"));
        assert!(report(&bad("paper = \"letter\"", "paper = \"napkin\"")).contains("page.paper"));
        let t = SUBLI.replace("# icc = \"printer.icc\"", "icc = \"../../etc/x.icc\"");
        assert!(report(&check_system(&t, None).unwrap_err()).contains("page.icc"));
        // Board fields don't belong in a system profile.
        let t = format!("{SUBLI}\n[pump]\nbit = 0x02\n");
        assert!(check_system(&t, None).is_err());
    }

    #[test]
    fn check_any_dispatches_on_the_backend() {
        assert!(matches!(
            check_any(SUBLI, None),
            Ok((AnyPrinter::System(_), _))
        ));
        assert!(matches!(
            check_any(PRO, None),
            Ok((AnyPrinter::Board(_), _))
        ));
        // A board profile can't claim the system backend without [page]
        // (it's checked as a system profile and its board sections refused).
        let t = with(PRO, "backend = \"wly-fx3\"", "backend = \"system\"");
        assert!(check_any(&t, None).is_err());
    }

    #[test]
    fn old_status_names_still_read() {
        for (old, new) in [
            ("tested", Status::Stable),
            ("community", Status::Beta),
            ("experimental", Status::Alpha),
        ] {
            let t = with(PRO, "status = \"stable\"", &format!("status = \"{old}\""));
            assert_eq!(check(&t, None).unwrap().0.status, new, "{old}");
        }
    }

    #[test]
    fn the_template_passes_its_own_check() {
        let t = include_str!("../../../profiles/TEMPLATE.toml");
        let (p, _) = check(t, Some("TEMPLATE.toml")).expect("the template is usable");
        assert_eq!(p.status, Status::Alpha);
        assert!(!p.cutter);
    }

    #[test]
    fn the_report_marks_each_line() {
        let (_, notes) = check(ORIG, None).unwrap();
        let r = report(&notes);
        assert!(r.starts_with("✓ backend wly-fx3 found"), "{r}");
        assert!(r.contains("! cutter not present"), "{r}");
        let bad = check(&with(PRO, "bit = 0x02", "bit = 0x10"), None).unwrap_err();
        assert!(report(&bad).contains("✕ pump.bit 0x10"));
    }
}
