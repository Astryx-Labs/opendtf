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
    pub maintenance: MaintenanceSection,
    pub feed: Option<FeedSection>,
    pub film: Option<FilmSection>,
    #[serde(default)]
    pub cutter: CutterSection,
    #[serde(default)]
    pub color: ColorSection,
    pub print: Option<PrintSection>,
    #[serde(default)]
    pub text: TextSection,
}

/// `[print]`: the print modes the printer offers.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrintSection {
    /// `["720x1080", "720x1440"]`; `["720x1440"]` if absent.
    pub modes: Option<Vec<String>>,
    /// One of `modes`; the first if absent.
    pub default_mode: Option<String>,
    /// Modes that may also print with three drop sizes (`["720x1080"]` on
    /// the M1630 Pro: Colorbox's SML); none if absent.
    pub three_drops: Option<Vec<String>>,
    /// Drop sizes (2 or 3) where both are offered, until the user picks:
    /// 3 on the original M1630 (Wellprint prints it with three, ben-r6);
    /// 2 if absent.
    pub default_drops: Option<u8>,
}

/// `[color]`: the built-in color model used when no printer profile
/// package is loaded.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ColorSection {
    /// `"m1630-pro"` (the default), `"m1630-pro-1080"` or `"m1630-original"`.
    pub builtin: Option<String>,
    /// Instead of `builtin`: one built-in per print mode, the first used for
    /// a mode none was made for (its inks scaled to that mode's rows).
    pub builtins: Option<Vec<String>>,
}

/// Which of OpenDTF's fitted built-in color models a printer uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ColorBuiltin {
    /// Fitted to the M1630 Pro's profile package.
    #[default]
    M1630Pro,
    /// Fitted to the original M1630's Colorbox equipment profile, then the
    /// M1630 Pro's ML 720×1080 calibration.
    M1630Original,
    /// Fitted to the M1630 Pro's ML 720×1080 profile package.
    M1630Pro1080,
    /// Fitted to the M1630 Pro's SML 720×1080 package (three drop sizes).
    M1630ProSml1080,
}

impl ColorBuiltin {
    pub fn key(self) -> &'static str {
        match self {
            ColorBuiltin::M1630Pro => "m1630-pro",
            ColorBuiltin::M1630Original => "m1630-original",
            ColorBuiltin::M1630Pro1080 => "m1630-pro-1080",
            ColorBuiltin::M1630ProSml1080 => "m1630-pro-sml-1080",
        }
    }

    /// The drop sizes the model was made for (2, or 3 for the SML model).
    pub fn reference_drops(self) -> u8 {
        match self {
            ColorBuiltin::M1630ProSml1080 => 3,
            _ => 2,
        }
    }

    /// The rows per inch the model was made for (its inks are per row).
    pub fn reference_dpi_y(self) -> u32 {
        match self {
            ColorBuiltin::M1630Pro => 1440,
            ColorBuiltin::M1630Original
            | ColorBuiltin::M1630Pro1080
            | ColorBuiltin::M1630ProSml1080 => 1080,
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "m1630-pro" => Some(ColorBuiltin::M1630Pro),
            "m1630-original" => Some(ColorBuiltin::M1630Original),
            "m1630-pro-1080" => Some(ColorBuiltin::M1630Pro1080),
            "m1630-pro-sml-1080" => Some(ColorBuiltin::M1630ProSml1080),
            _ => None,
        }
    }

    /// How the Color section names it.
    pub fn label(self) -> &'static str {
        match self {
            ColorBuiltin::M1630Pro => "Built-in M1630 Pro profile",
            ColorBuiltin::M1630Original => "Built-in M1630 profile",
            ColorBuiltin::M1630Pro1080 => "Built-in M1630 Pro profile (720 × 1080)",
            ColorBuiltin::M1630ProSml1080 => "Built-in M1630 Pro profile (720 × 1080, 3 drops)",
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
    /// Whether OpenDTF turns the white-ink circulation on (start-up, after a
    /// clean, a job, a cut). `false`: it's kept off, as Wellprint keeps it
    /// on the original M1630. On if absent.
    #[serde(default = "yes")]
    pub white_circulation: bool,
}

fn yes() -> bool {
    true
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
    /// The move to a pass's pre-roll (job start, repositions), `[table,
    /// divider]`. The slow profile (1600, 38519772) if absent.
    #[serde(default)]
    pub preroll_move: Option<[u32; 2]>,
    /// The return toward home at the end of a job, `[table, divider]`. The
    /// slow profile if absent.
    #[serde(default)]
    pub return_move: Option<[u32; 2]>,
    /// The longest single move on `preroll_move`, encoder counts: a longer
    /// move to a pass's pre-roll goes in hops of at most this, each from the
    /// settled position and checked on arrival. No limit if absent.
    #[serde(default)]
    pub preroll_max_counts: Option<i32>,
    /// A positioning move longer than `preroll_max_counts` and at least this
    /// long (counts) goes in ONE move on the print setting (unarmed),
    /// checked on arrival; the hops are only the fallback when it arrives
    /// short. Hops only if absent.
    #[serde(default)]
    pub long_move_min_counts: Option<i32>,
    /// The shortest move to a pre-roll, encoder counts: a shorter one goes
    /// further in the same direction (more run-up), or with a detour at the
    /// ends of the travel ([`crate::motion::short_move_plan`]). No minimum
    /// if absent.
    #[serde(default)]
    pub preroll_min_counts: Option<i32>,
    /// Set bit 4 (0x10) in the 0x4108 values as Wellprint does on the
    /// original M1630. Its function isn't known: accepted but not used yet.
    #[serde(default)]
    pub reg_4108_bit4: bool,
}

/// `[maintenance]`: the station's moves and the job-start spit.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MaintenanceSection {
    /// The wipe sweep, carriage steps from the wipe start (3000..4300).
    pub wipe_sweep_steps: Option<u32>,
    /// The clean's return home after the sweep: divider of the table-400
    /// move (40,000,000..400,000,000).
    pub clean_return_divider: Option<u32>,
    /// After the head block, raise the tray straight to the cap (+1350)
    /// instead of lowering it first.
    #[serde(default)]
    pub cap_from_clean: bool,
    /// Tray height during a job's head block and spit (800..2000).
    pub job_tray_height: Option<u32>,
    /// The job-start spit (pump on), ms (2000..6000).
    pub spit_ms: Option<u64>,
}

/// The maintenance values in use (the M1630 Pro's by default).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Maintenance {
    pub wipe_sweep_steps: u32,
    pub clean_return_divider: u32,
    pub cap_from_clean: bool,
    pub job_tray_height: u32,
    pub spit_ms: u64,
    pub preroll_move: Move,
    pub return_move: Move,
    /// See [`MotionSection::preroll_max_counts`] (`None`: one move).
    pub preroll_max_counts: Option<i32>,
    /// See [`MotionSection::long_move_min_counts`] (`None`: hops only).
    pub long_move_min_counts: Option<i32>,
    /// See [`MotionSection::preroll_min_counts`] (`None`: no minimum).
    pub preroll_min_counts: Option<i32>,
}

/// The M1630 Pro's: today's constants.
pub const PRO_MAINTENANCE: Maintenance = Maintenance {
    wipe_sweep_steps: 3_470,
    clean_return_divider: 85_667_973,
    cap_from_clean: false,
    job_tray_height: 1_900,
    spit_ms: 5_000,
    preroll_move: crate::motion::PROFILE_SLOW,
    return_move: crate::motion::PROFILE_SLOW,
    preroll_max_counts: None,
    long_move_min_counts: None,
    preroll_min_counts: None,
};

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
    /// Where a home-ward pass starts firing, counts past X1 + the origin:
    /// one value per speed (High, Medium, Low), or one for every speed.
    /// The M1630 Pro's if absent (574, 572, 570).
    #[serde(default)]
    pub home_fire_bias: Option<Vec<i32>>,
    /// Film between its home-side edge and the print start, mm: the film
    /// guard the edge runs under (0–40; [`FILM_EDGE_DEFAULT_MM`] if absent).
    pub film_edge_to_print_start_mm: Option<f32>,
    /// Film the far-side guard covers at the film's far edge, mm (0–40;
    /// [`FAR_GUARD_DEFAULT_MM`] if absent; 0 without a far guard).
    pub far_film_guard_mm: Option<f32>,
}

/// The far-side film guard when a profile doesn't say: stock M1630s ship
/// with guards on both sides.
pub const FAR_GUARD_DEFAULT_MM: f32 = 12.5;

/// Film edge to print start when a profile doesn't say: the M1630 Pro's,
/// measured by the owner (2026-12-27: ≈13 mm at the 105 mm print start).
pub const FILM_EDGE_DEFAULT_MM: f32 = 12.5;
/// Hard limit of the film edge to print start, mm.
pub const FILM_EDGE_RANGE_MM: (f32, f32) = (0.0, 40.0);

/// `[feed]`: the film feed motor's scale.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FeedSection {
    /// Feed motor steps per head nozzle (1/180 in), as a fraction
    /// `[numerator, denominator]`: the M1630 Pro's 728091/18000 (286.65
    /// steps per mm), the original's 6009/149 (Wellprint's CaliInfo_Step).
    pub steps_per_nozzle: [u32; 2],
}

/// `[film]`: how the printer's frame relates to the image.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FilmSection {
    /// 0 (the M1630 Pro) or 180: the job is turned half a turn (printed
    /// bottom-first, X reversed), on top of the user's Mirror.
    pub image_rotation: u32,
}

/// The M1630 Pro's feed scale: steps per nozzle (728091/18000).
pub const PRO_FEED: (u32, u32) = (728_091, 18_000);
/// The M1630 Pro's home-ward fire bias per speed (High, Medium, Low).
pub const PRO_HOME_FIRE_BIAS: [i32; 3] = [574, 572, 570];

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
    /// [`CarriageSection::home_fire_bias`], counts.
    pub home_fire_bias_range: (i32, i32),
    /// [`FeedSection::steps_per_nozzle`] as a number (±5 % of the Pro's).
    pub feed_range: (f64, f64),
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
    home_fire_bias_range: (540, 610),
    feed_range: (38.4, 42.5),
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
    /// Film between its home-side edge and the print start, mm (the guard).
    pub film_edge_mm: f32,
    /// Film the far-side guard covers, mm.
    pub far_guard_mm: f32,
    /// Added to every print origin (both directions), encoder counts.
    pub origin_offset_counts: i32,
    /// Home-ward fire bias per speed (High, Medium, Low), counts.
    pub home_fire_bias: [i32; 3],
    /// Feed motor steps per nozzle (1/180 in), `(numerator, denominator)`.
    pub feed: (u32, u32),
    /// 0 or 180: the job turned half a turn for this printer's frame.
    pub image_rotation: u32,
    /// The station's moves and the job-start spit.
    pub maintenance: Maintenance,
    pub cutter: bool,
    /// The built-in color model without a profile package.
    pub color_builtin: ColorBuiltin,
    /// Every built-in, one per mode (the first is [`Self::color_builtin`]).
    pub color_builtins: Vec<ColorBuiltin>,
    /// The print modes this printer offers (`[print] modes`), and its
    /// default.
    pub modes: Vec<crate::mode::PrintMode>,
    pub default_mode: crate::mode::PrintMode,
    /// The modes that may also print with three drop sizes.
    pub three_drop_modes: Vec<crate::mode::PrintMode>,
    /// 2 or 3: the drop sizes where both are offered, until chosen.
    pub default_drops: u8,
    /// `[text] status`: where the profile stands, in one line.
    pub status_text: Option<String>,
    pub motion_text: String,
    pub pump_text: String,
    pub cutter_text: String,
    /// Warnings from the check (kept as notes).
    pub warnings: Vec<String>,
}

impl Printer {
    /// The built-in color for printing at `mode`, and the factor its inks
    /// are scaled by: its own model if one was made for that mode (1.0),
    /// else the first, scaled to the mode's rows (a 1080 model printed at
    /// 1440 puts 0.75 of its ink per row, so each area gets the same ink).
    pub fn color_builtin_for(&self, mode: crate::mode::PrintMode) -> (ColorBuiltin, f32) {
        match self
            .color_builtins
            .iter()
            .find(|b| b.reference_dpi_y() == mode.dpi_y && b.reference_drops() == mode.drops)
        {
            Some(b) => (*b, 1.0),
            None => (
                self.color_builtin,
                self.color_builtin.reference_dpi_y() as f32 / mode.dpi_y as f32,
            ),
        }
    }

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
    let film_edge_mm = match file
        .carriage
        .as_ref()
        .and_then(|c| c.film_edge_to_print_start_mm)
    {
        None => FILM_EDGE_DEFAULT_MM,
        Some(v) if (FILM_EDGE_RANGE_MM.0..=FILM_EDGE_RANGE_MM.1).contains(&v) => v,
        Some(v) => {
            err(
                &mut notes,
                format!(
                    "carriage.film_edge_to_print_start_mm {v} is outside {}..={}",
                    FILM_EDGE_RANGE_MM.0, FILM_EDGE_RANGE_MM.1
                ),
            );
            FILM_EDGE_DEFAULT_MM
        }
    };
    let far_guard_mm = match file.carriage.as_ref().and_then(|c| c.far_film_guard_mm) {
        None => FAR_GUARD_DEFAULT_MM,
        Some(v) if (FILM_EDGE_RANGE_MM.0..=FILM_EDGE_RANGE_MM.1).contains(&v) => v,
        Some(v) => {
            err(
                &mut notes,
                format!(
                    "carriage.far_film_guard_mm {v} is outside {}..={}",
                    FILM_EDGE_RANGE_MM.0, FILM_EDGE_RANGE_MM.1
                ),
            );
            FAR_GUARD_DEFAULT_MM
        }
    };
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
                - c.home_fire_bias
                    .as_ref()
                    .and_then(|v| v.first().copied())
                    .unwrap_or(PRO_HOME_FIRE_BIAS[0])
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

    // Home-ward fire bias.
    let home_fire_bias = match file
        .carriage
        .as_ref()
        .and_then(|c| c.home_fire_bias.as_ref())
    {
        None => PRO_HOME_FIRE_BIAS,
        Some(v) => {
            let (lo, hi) = be.home_fire_bias_range;
            let all = match v.as_slice() {
                [one] => Some([*one; 3]),
                [h, m, l] => Some([*h, *m, *l]),
                _ => None,
            };
            match all {
                Some(b) if b.iter().all(|x| (lo..=hi).contains(x)) => b,
                Some(b) => {
                    err(
                        &mut notes,
                        format!("carriage.home_fire_bias {b:?} is outside {lo}..={hi}"),
                    );
                    PRO_HOME_FIRE_BIAS
                }
                None => {
                    err(
                        &mut notes,
                        "carriage.home_fire_bias: give one value, or three (High, Medium, Low)"
                            .into(),
                    );
                    PRO_HOME_FIRE_BIAS
                }
            }
        }
    };

    // Film feed scale.
    let feed = match &file.feed {
        None => PRO_FEED,
        Some(f) => {
            let [n, d] = f.steps_per_nozzle;
            let (lo, hi) = be.feed_range;
            let v = if d == 0 { 0.0 } else { n as f64 / d as f64 };
            if d == 0 || d > 1_000_000 || !(lo..=hi).contains(&v) {
                err(
                    &mut notes,
                    format!(
                        "feed.steps_per_nozzle {n}/{d} is outside {lo}..={hi} steps per nozzle"
                    ),
                );
                PRO_FEED
            } else {
                (n, d)
            }
        }
    };

    // Image rotation.
    let image_rotation = match &file.film {
        None => 0,
        Some(f) if f.image_rotation == 0 || f.image_rotation == 180 => f.image_rotation,
        Some(f) => {
            err(
                &mut notes,
                format!("film.image_rotation {}: use 0 or 180", f.image_rotation),
            );
            0
        }
    };

    // Maintenance moves, each against its hard limit.
    let mut maintenance = PRO_MAINTENANCE;
    {
        let m = &file.maintenance;
        let mut check = |name: &str, v: Option<u64>, lo: u64, hi: u64| -> Option<u64> {
            let v = v?;
            if (lo..=hi).contains(&v) {
                Some(v)
            } else {
                err(
                    &mut notes,
                    format!("maintenance.{name} {v} is outside {lo}..={hi}"),
                );
                None
            }
        };
        if let Some(v) = check(
            "wipe_sweep_steps",
            m.wipe_sweep_steps.map(u64::from),
            3_000,
            4_300,
        ) {
            maintenance.wipe_sweep_steps = v as u32;
        }
        if let Some(v) = check(
            "clean_return_divider",
            m.clean_return_divider.map(u64::from),
            40_000_000,
            400_000_000,
        ) {
            maintenance.clean_return_divider = v as u32;
        }
        if let Some(v) = check(
            "job_tray_height",
            m.job_tray_height.map(u64::from),
            800,
            2_000,
        ) {
            maintenance.job_tray_height = v as u32;
        }
        if let Some(v) = check("spit_ms", m.spit_ms, 2_000, 6_000) {
            maintenance.spit_ms = v;
        }
        maintenance.cap_from_clean = m.cap_from_clean;
    }
    if let Some(mo) = &file.motion {
        // Never faster than the fastest captured move (13.6 M at table 1600).
        let mut moves = |name: &str, v: Option<[u32; 2]>| -> Option<Move> {
            let [t, d] = v?;
            if (50..=4_000).contains(&t) && (13_000_000..=2_000_000_000).contains(&d) {
                Some(Move {
                    table_len: t as u16,
                    divider: d,
                })
            } else {
                err(
                    &mut notes,
                    format!(
                        "motion.{name} [{t}, {d}]: table 50..=4000, divider 13000000..=2000000000"
                    ),
                );
                None
            }
        };
        if let Some(m) = moves("preroll_move", mo.preroll_move) {
            maintenance.preroll_move = m;
        }
        if let Some(m) = moves("return_move", mo.return_move) {
            maintenance.return_move = m;
        }
        match mo.preroll_max_counts {
            Some(n) if (200..=14_000).contains(&n) => maintenance.preroll_max_counts = Some(n),
            Some(n) => err(
                &mut notes,
                format!("motion.preroll_max_counts {n}: 200..=14000"),
            ),
            None => {}
        }
        match mo.long_move_min_counts {
            Some(n) if (3_000..=14_000).contains(&n) => maintenance.long_move_min_counts = Some(n),
            Some(n) => err(
                &mut notes,
                format!("motion.long_move_min_counts {n}: 3000..=14000"),
            ),
            None => {}
        }
        match mo.preroll_min_counts {
            Some(n) if (100..=2_000).contains(&n) => maintenance.preroll_min_counts = Some(n),
            Some(n) => err(
                &mut notes,
                format!("motion.preroll_min_counts {n}: 100..=2000"),
            ),
            None => {}
        }
        if mo.reg_4108_bit4 {
            warnings
                .push("motion.reg_4108_bit4: not used yet (its function isn't verified)".into());
        }
    }

    // Built-in color: one, or one per mode.
    let keys: Vec<String> = match (&file.color.builtin, &file.color.builtins) {
        (Some(_), Some(_)) => {
            err(
                &mut notes,
                "color: give builtin or builtins, not both".into(),
            );
            vec![]
        }
        (Some(k), None) => vec![k.clone()],
        (None, Some(ks)) => ks.clone(),
        (None, None) => vec![],
    };
    let mut color_builtins: Vec<ColorBuiltin> = Vec::new();
    for k in &keys {
        match ColorBuiltin::parse(k) {
            Some(c)
                if color_builtins.iter().any(|b| {
                    b.reference_dpi_y() == c.reference_dpi_y()
                        && b.reference_drops() == c.reference_drops()
                }) =>
            {
                err(
                    &mut notes,
                    format!("color.builtins {k:?}: two built-ins for the same mode"),
                )
            }
            Some(c) => color_builtins.push(c),
            None => err(
                &mut notes,
                format!(
                    "color.builtin {k:?}: use \"m1630-pro\", \"m1630-pro-1080\" or \"m1630-original\""
                ),
            ),
        }
    }
    if color_builtins.is_empty() {
        color_builtins.push(ColorBuiltin::default());
    }
    let color_builtin = color_builtins[0];

    // Print modes.
    let mut modes = Vec::new();
    let print = file.print.clone().unwrap_or_default();
    for k in print.modes.unwrap_or_else(|| vec!["720x1440".into()]) {
        match crate::mode::PrintMode::parse(&k) {
            Some(m) if !modes.contains(&m) => modes.push(m),
            Some(_) => err(&mut notes, format!("print.modes {k:?}: listed twice")),
            None => err(
                &mut notes,
                format!("print.modes {k:?}: use \"720x1080\" or \"720x1440\""),
            ),
        }
    }
    if modes.is_empty() {
        modes.push(crate::mode::ML_720X1440);
    }
    let mut three_drop_modes = Vec::new();
    for k in print.three_drops.clone().unwrap_or_default() {
        match crate::mode::PrintMode::parse(&k).filter(|m| modes.contains(m)) {
            Some(m) => three_drop_modes.push(m),
            None => err(
                &mut notes,
                format!("print.three_drops {k:?}: not one of print.modes"),
            ),
        }
    }
    let default_drops = match print.default_drops {
        None | Some(2) => 2,
        Some(3) if !three_drop_modes.is_empty() => 3,
        Some(n) => {
            err(
                &mut notes,
                format!("print.default_drops {n}: 2, or 3 with print.three_drops"),
            );
            2
        }
    };
    let default_mode = match print.default_mode.as_deref() {
        None => modes[0],
        Some(k) => match crate::mode::PrintMode::parse(k).filter(|m| modes.contains(m)) {
            Some(m) => m,
            None => {
                err(
                    &mut notes,
                    format!("print.default_mode {k:?}: not one of print.modes"),
                );
                modes[0]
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
        film_edge_mm,
        far_guard_mm,
        origin_offset_counts: origin_offset,
        home_fire_bias,
        feed,
        image_rotation,
        maintenance,
        cutter,
        color_builtin,
        color_builtins,
        modes,
        default_mode,
        three_drop_modes,
        default_drops,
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
// Few of these exist (one per listed printer): the size doesn't matter.
#[allow(clippy::large_enum_variant)]
pub enum AnyPrinter {
    /// A printer on a USB board OpenDTF drives itself.
    Board(Printer),
    /// A printer on the computer's own driver.
    System(SystemPrinter),
    /// An Epson inkjet on OpenDTF's own ESC/P2 driver ([`crate::escp`]).
    Escp(Box<crate::escp::EscpProfile>),
}

impl AnyPrinter {
    /// A board profile's status; printers on the computer's own driver
    /// have none.
    pub fn status(&self) -> Option<Status> {
        match self {
            AnyPrinter::Board(p) => Some(p.status),
            AnyPrinter::System(_) => None,
            AnyPrinter::Escp(p) => Some(p.status),
        }
    }
    pub fn id(&self) -> &str {
        match self {
            AnyPrinter::Board(p) => &p.id,
            AnyPrinter::System(p) => &p.id,
            AnyPrinter::Escp(p) => &p.id,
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
    } else if backend.as_deref() == Some(crate::escp::BACKEND) {
        crate::escp::check_profile(text)
            .map(|p| {
                let ok = Note::Ok(format!("{} ({})", p.name, crate::escp::BACKEND));
                (AnyPrinter::Escp(Box::new(p)), vec![ok])
            })
            .map_err(|e| e.into_iter().map(Note::Error).collect())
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

    /// The per-printer values moved into profiles: the Pro's are the old
    /// constants (and the defaults when a section is absent); the original's
    /// come from Ben's Wellprint captures; out-of-range values are refused.
    #[test]
    fn per_printer_values_come_from_the_profile() {
        let (p, _) = check(PRO, None).unwrap();
        assert_eq!(p.feed, PRO_FEED);
        assert_eq!(p.home_fire_bias, PRO_HOME_FIRE_BIAS);
        assert_eq!(
            p.home_fire_bias,
            [
                crate::pass::PrintSpeed::High.home_fire_bias(),
                crate::pass::PrintSpeed::Medium.home_fire_bias(),
                crate::pass::PrintSpeed::Low.home_fire_bias(),
            ]
        );
        assert_eq!((p.image_rotation, p.pump.white_circulation), (0, true));
        let (o, _) = check(ORIG, None).unwrap();
        assert_eq!(o.feed, (6009, 149));
        assert_eq!(o.home_fire_bias, [571; 3]);
        assert_eq!((o.image_rotation, o.pump.white_circulation), (0, false));
        assert_eq!(o.origin_offset_counts, 0);
        assert_eq!(o.pump.load_ink_ms, 7_600);
        // Absent sections: the Pro's values.
        let bare = PRO
            .replace("home_fire_bias = [574, 572, 570]\n", "")
            .replace("[feed]\n", "")
            .replace("steps_per_nozzle = [728091, 18000]\n", "")
            .replace("[film]\nimage_rotation = 0\n", "");
        let (b, _) = check(&bare, None).unwrap();
        assert_eq!(
            (b.feed, b.home_fire_bias, b.image_rotation),
            (PRO_FEED, PRO_HOME_FIRE_BIAS, 0)
        );
        // Limits.
        let bad = |from: &str, to: &str, what: &str| {
            let e = errors(&with(ORIG, from, to));
            assert!(e.iter().any(|m| m.contains(what)), "{to}: {e:?}");
        };
        bad(
            "steps_per_nozzle = [6009, 149]",
            "steps_per_nozzle = [6009, 100]",
            "feed.steps_per_nozzle",
        );
        bad(
            "steps_per_nozzle = [6009, 149]",
            "steps_per_nozzle = [6009, 0]",
            "feed.steps_per_nozzle",
        );
        bad(
            "home_fire_bias = [571]",
            "home_fire_bias = [700]",
            "carriage.home_fire_bias",
        );
        bad(
            "home_fire_bias = [571]",
            "home_fire_bias = [571, 571]",
            "carriage.home_fire_bias",
        );
        bad(
            "image_rotation = 0",
            "image_rotation = 90",
            "film.image_rotation",
        );
        // The station moves and spit: the Pro's constants by default, the
        // original's Wellprint values, out-of-range values refused.
        assert_eq!(p.maintenance, PRO_MAINTENANCE);
        let m = o.maintenance;
        assert_eq!(
            (m.wipe_sweep_steps, m.clean_return_divider, m.cap_from_clean),
            (4_270, 161_333_284, true)
        );
        assert_eq!((m.job_tray_height, m.spit_ms), (1_000, 4_000));
        assert_eq!(
            (m.preroll_move.table_len, m.preroll_move.divider),
            (1_600, 13_649_728)
        );
        assert_eq!(
            (m.return_move.table_len, m.return_move.divider),
            (850, 24_873_481)
        );
        bad(
            "wipe_sweep_steps = 4270",
            "wipe_sweep_steps = 5000",
            "maintenance.wipe_sweep_steps",
        );
        bad(
            "job_tray_height = 1000",
            "job_tray_height = 3000",
            "maintenance.job_tray_height",
        );
        bad("spit_ms = 4000", "spit_ms = 9000", "maintenance.spit_ms");
        bad(
            "clean_return_divider = 161333284",
            "clean_return_divider = 1000",
            "maintenance.clean_return_divider",
        );
        bad(
            "return_move = [850, 24873481]",
            "return_move = [850, 1000000]",
            "motion.return_move",
        );
        bad(
            "preroll_move = [1600, 13649728]",
            "preroll_move = [9000, 13649728]",
            "motion.preroll_move",
        );
        // Long pre-roll moves in hops on the original only (r6b).
        assert_eq!(m.preroll_max_counts, Some(1_000));
        assert_eq!(p.maintenance.preroll_max_counts, None);
        bad(
            "preroll_max_counts = 1000",
            "preroll_max_counts = 50",
            "motion.preroll_max_counts",
        );
        // Three drop sizes: the Pro at 720 × 1080 (its SML model).
        assert_eq!(p.three_drop_modes, [crate::mode::ML_720X1080]);
        // The original too, three by default (as Wellprint, ben-r6), with
        // its own built-in color (no three-drop model: scale 1.0).
        assert_eq!(o.three_drop_modes, [crate::mode::ML_720X1080]);
        assert_eq!((o.default_drops, p.default_drops), (3, 2));
        assert_eq!(
            o.color_builtin_for(crate::mode::SML_720X1080),
            (ColorBuiltin::M1630Original, 1.0)
        );
        assert_eq!(
            p.color_builtin_for(crate::mode::SML_720X1080),
            (ColorBuiltin::M1630ProSml1080, 1.0)
        );
        // Both film guards: 12.5 mm on each stock M1630, limits checked.
        assert_eq!((p.film_edge_mm, p.far_guard_mm), (12.5, 12.5));
        assert_eq!((o.film_edge_mm, o.far_guard_mm), (12.5, 12.5));
        bad(
            "far_film_guard_mm = 12.5",
            "far_film_guard_mm = 55",
            "carriage.far_film_guard_mm",
        );
        let no_far = PRO.replace("far_film_guard_mm = 12.5\n", "");
        assert_eq!(
            check(&no_far, None).unwrap().0.far_guard_mm,
            FAR_GUARD_DEFAULT_MM
        );
        // Built-ins and print modes: the Pro has a model per mode and prints
        // 720 × 1440 by default; the original has its 1080 model, printed
        // at 1440 with 0.75 of the ink per row.
        use crate::mode::{ML_720X1080, ML_720X1440};
        assert_eq!(
            p.color_builtins,
            [
                ColorBuiltin::M1630Pro,
                ColorBuiltin::M1630Pro1080,
                ColorBuiltin::M1630ProSml1080
            ]
        );
        assert_eq!(
            (p.modes.clone(), p.default_mode),
            (vec![ML_720X1440, ML_720X1080], ML_720X1440)
        );
        assert_eq!(
            p.color_builtin_for(ML_720X1440),
            (ColorBuiltin::M1630Pro, 1.0)
        );
        assert_eq!(
            p.color_builtin_for(ML_720X1080),
            (ColorBuiltin::M1630Pro1080, 1.0)
        );
        assert_eq!(
            (o.modes.clone(), o.default_mode),
            (vec![ML_720X1080, ML_720X1440], ML_720X1080)
        );
        assert_eq!(
            o.color_builtin_for(ML_720X1080),
            (ColorBuiltin::M1630Original, 1.0)
        );
        assert_eq!(
            o.color_builtin_for(ML_720X1440),
            (ColorBuiltin::M1630Original, 0.75)
        );
        bad(
            "default_mode = \"720x1080\"",
            "default_mode = \"720x2160\"",
            "print.default_mode",
        );
        bad(
            "modes = [\"720x1080\", \"720x1440\"]",
            "modes = [\"720x1080\", \"720x900\"]",
            "print.modes",
        );
        bad(
            "builtin = \"m1630-original\"",
            "builtins = [\"m1630-original\", \"m1630-pro-1080\"]",
            "same mode",
        );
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
            Some("Tested on a real M1630 by its owner; print quality is still being fine-tuned.")
        );
        // Absent: the Pro's. Unknown: refused.
        let t = PRO.replace("builtins = [\"m1630-pro\", \"m1630-pro-1080\"]\n", "");
        assert_eq!(
            check(&t, None).unwrap().0.color_builtin,
            ColorBuiltin::M1630Pro
        );
        let e = errors(&with(
            ORIG,
            "builtin = \"m1630-original\"",
            "builtin = \"epson\"",
        ));
        assert!(e.iter().any(|m| m.contains("color.builtin")), "{e:?}");
    }

    /// The origin offset: 0 for both M1630s (Wellprint fires sheet column c
    /// at 2608 + c; ben-r5), checked against its limits and the printable
    /// width it leaves when a profile sets one.
    #[test]
    fn the_origin_offset_is_checked() {
        let (o, _) = check(ORIG, None).unwrap();
        assert_eq!(o.origin_offset_counts, 0);
        let (p, _) = check(PRO, None).unwrap();
        assert_eq!(p.origin_offset_counts, 0, "absent is 0");
        let e = errors(&with(
            ORIG,
            "origin_offset_counts = 0",
            "origin_offset_counts = 1600",
        ));
        assert!(
            e.iter().any(|m| m.contains("origin_offset_counts 1600")),
            "{e:?}"
        );
        let e = errors(&with(
            ORIG,
            "origin_offset_counts = 0",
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
            "origin_offset_counts = 0",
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
