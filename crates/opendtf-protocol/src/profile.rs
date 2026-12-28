//! Calibrated printer settings (`printer.toml`, next to the start-up script).
//!
//! Each printer keeps its own values, keyed by its printer profile
//! ([`crate::model::PrinterModel::key`]; OpenDTF can't tell two printers of
//! one model apart over USB, so it is one set per model):
//!
//! - `max_travel`: the highest carriage target a print job may use, written
//!   by Measure… / `opendtf travel-test`. The default is
//!   [`DEFAULT_MAX_TRAVEL`] (13 600, from the user's Colorbox prints); the
//!   effective limit never exceeds [`TRAVEL_CEILING`] (13 900).
//! - `feed_adjust`: the feed calibration, hundredths of a percent on the
//!   printer profile's feed scale, clamped to ±[`crate::weave::FEED_ADJUST_MAX`].
//!
//! Format (a tiny TOML subset: `key = integer` lines, `[printers."<key>"]`
//! sections, `#` comments):
//!
//! ```text
//! [printers."m1630-pro"]
//! max_travel = 13786
//! feed_adjust = 0
//! ```
//!
//! Files from before 1.12 had the two values at the top, for the whole
//! computer. Until a printer is chosen they apply as before; choosing one
//! ([`migrate_to`]) moves them to that printer.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::motion::{DEFAULT_MAX_TRAVEL, Limits, TRAVEL_CEILING, print_limits};

/// File name, in the directory of [`crate::startup::default_script_path`].
pub const FILE_NAME: &str = "printer.toml";

/// One printer's calibrated values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PrinterProfile {
    /// Highest carriage target (encoder counts) a print job may command, as
    /// stored. Use [`Self::effective_max_travel`] for the clamped value.
    pub max_travel: i32,
    /// Feed calibration, hundredths of a percent on top of the printer
    /// profile's feed scale (Settings › Calibration › Feed), clamped to
    /// ±[`crate::weave::FEED_ADJUST_MAX`]. 0 if absent.
    pub feed_adjust: i32,
    /// Film edge to print start, tenths of a mm on top of the printer
    /// profile's (Settings › Printers › Calibration), clamped to
    /// ±[`FILM_EDGE_ADJUST_MAX`]. 0 if absent.
    pub film_edge_adjust: i32,
    /// Far-side film guard, tenths of a mm on top of the printer profile's,
    /// clamped to ±[`FAR_GUARD_ADJUST_MAX`] (the total is kept within
    /// 0–40 mm). 0 if absent.
    pub far_guard_adjust: i32,
}

/// Far-guard adjustment limit, tenths of a mm (±40 mm).
pub const FAR_GUARD_ADJUST_MAX: i32 = 400;

/// Film edge adjustment limit, tenths of a mm (±20 mm; the result is also
/// kept within the profile's hard limit).
pub const FILM_EDGE_ADJUST_MAX: i32 = 200;

impl Default for PrinterProfile {
    fn default() -> Self {
        Self {
            max_travel: DEFAULT_MAX_TRAVEL,
            feed_adjust: 0,
            film_edge_adjust: 0,
            far_guard_adjust: 0,
        }
    }
}

/// The printer whose values [`PrinterProfile::load`] returns: set by the app
/// when a printer is chosen; the M1630 Pro's otherwise (the CLI).
static SELECTED: Mutex<Option<String>> = Mutex::new(None);

/// Choose the printer whose values [`PrinterProfile::load`] returns.
pub fn select(key: &str) {
    if let Ok(mut s) = SELECTED.lock() {
        *s = Some(key.to_string());
    }
}

/// The chosen printer's key (the M1630 Pro's if none was chosen).
pub fn selected_key() -> String {
    SELECTED
        .lock()
        .ok()
        .and_then(|s| s.clone())
        .unwrap_or_else(|| crate::model::PrinterModel::Pro.key().to_string())
}

/// Move a pre-1.12 file's computer-wide values to printer `key` and save it
/// (nothing happens if there are none). Returns whether it changed the file.
pub fn migrate_to(path: &Path, key: &str) -> Result<bool, String> {
    let mut f = PrinterFile::load_from(path)?;
    if !f.migrate(key) {
        return Ok(false);
    }
    f.save_to(path)?;
    Ok(true)
}

impl PrinterProfile {
    /// `printer.toml` next to the start-up script, or `None` without a home
    /// directory.
    pub fn default_path() -> Option<PathBuf> {
        Some(crate::startup::default_script_path()?.with_file_name(FILE_NAME))
    }

    /// The limit print planning and the driver use:
    /// `min(max_travel, TRAVEL_CEILING)`.
    pub fn effective_max_travel(&self) -> i32 {
        print_limits(self.max_travel).max_target
    }

    /// Print-job carriage limits for this printer.
    pub fn limits(&self) -> Limits {
        print_limits(self.max_travel)
    }

    /// The chosen printer's values ([`select`]).
    pub fn load() -> (Self, Option<String>) {
        Self::load_for(&selected_key())
    }

    /// Printer `key`'s values from [`Self::default_path`]. Any problem gives
    /// the safe default plus a warning to show.
    pub fn load_for(key: &str) -> (Self, Option<String>) {
        let Some(path) = Self::default_path() else {
            return (Self::default(), None);
        };
        match PrinterFile::load_from(&path) {
            Ok(f) => (f.get(key), None),
            Err(e) => (
                Self::default(),
                Some(format!(
                    "printer profile unreadable ({e}); using the default carriage travel {DEFAULT_MAX_TRAVEL}"
                )),
            ),
        }
    }

    /// Change printer `key`'s values in the file at `path`, keeping every
    /// other printer's and this printer's other values. Returns the saved
    /// values.
    pub fn update_at(
        path: &Path,
        key: &str,
        change: impl FnOnce(&mut PrinterProfile),
    ) -> Result<PrinterProfile, String> {
        // An unreadable file is replaced (its values were unusable anyway).
        let mut f = PrinterFile::load_from(path).unwrap_or_default();
        let mut p = f.get(key);
        change(&mut p);
        let m = crate::weave::FEED_ADJUST_MAX;
        p.feed_adjust = p.feed_adjust.clamp(-m, m);
        p.film_edge_adjust = p
            .film_edge_adjust
            .clamp(-FILM_EDGE_ADJUST_MAX, FILM_EDGE_ADJUST_MAX);
        p.far_guard_adjust = p
            .far_guard_adjust
            .clamp(-FAR_GUARD_ADJUST_MAX, FAR_GUARD_ADJUST_MAX);
        f.migrate(key);
        f.printers.insert(key.to_string(), p);
        f.save_to(path)?;
        Ok(p)
    }

    /// [`Self::update_at`] on [`Self::default_path`] for the chosen printer.
    pub fn update(change: impl FnOnce(&mut PrinterProfile)) -> Result<PrinterProfile, String> {
        let path = Self::default_path().ok_or_else(|| "no settings folder".to_string())?;
        Self::update_at(&path, &selected_key(), change)
    }
}

/// The whole `printer.toml`: every printer's values.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PrinterFile {
    /// A pre-1.12 file's computer-wide values, if any.
    pub legacy: Option<PrinterProfile>,
    pub printers: BTreeMap<String, PrinterProfile>,
}

impl PrinterFile {
    /// Printer `key`'s values: its own; else, while a pre-1.12 file isn't
    /// moved to a printer yet, the computer-wide ones; else the default.
    pub fn get(&self, key: &str) -> PrinterProfile {
        match (self.printers.get(key), self.legacy) {
            (Some(p), _) => *p,
            (None, Some(l)) if self.printers.is_empty() => l,
            _ => PrinterProfile::default(),
        }
    }

    /// Give the computer-wide values to printer `key` (unless it has its
    /// own). Returns whether anything changed.
    pub fn migrate(&mut self, key: &str) -> bool {
        let Some(l) = self.legacy.take() else {
            return false;
        };
        self.printers.entry(key.to_string()).or_insert(l);
        true
    }

    pub fn parse(s: &str) -> Result<Self, String> {
        let mut f = Self::default();
        let mut section: Option<String> = None;
        let mut legacy = PrinterProfile::default();
        let mut has_legacy = false;
        for (i, line) in s.lines().enumerate() {
            let line = line.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            if let Some(h) = line.strip_prefix('[') {
                let name = h
                    .strip_suffix(']')
                    .and_then(|h| h.trim().strip_prefix("printers."))
                    .map(|k| k.trim().trim_matches('"').to_string())
                    .filter(|k| !k.is_empty())
                    .ok_or_else(|| format!("line {}: expected [printers.\"<key>\"]", i + 1))?;
                f.printers.entry(name.clone()).or_default();
                section = Some(name);
                continue;
            }
            let (k, v) = line
                .split_once('=')
                .ok_or_else(|| format!("line {}: expected `key = value`", i + 1))?;
            let (k, v) = (k.trim(), v.trim().replace('_', ""));
            let p = match &section {
                Some(name) => f.printers.get_mut(name).expect("section entry"),
                None => {
                    has_legacy |= k == "max_travel"
                        || k == "feed_adjust"
                        || k == "film_edge_adjust"
                        || k == "far_guard_adjust";
                    &mut legacy
                }
            };
            // Unknown keys are ignored (forward compatibility).
            if k == "max_travel" {
                let n: i32 = v
                    .parse()
                    .map_err(|_| format!("line {}: max_travel must be an integer", i + 1))?;
                if n <= 0 {
                    return Err(format!("line {}: max_travel must be positive", i + 1));
                }
                p.max_travel = n;
            } else if k == "feed_adjust" {
                let n: i32 = v
                    .parse()
                    .map_err(|_| format!("line {}: feed_adjust must be an integer", i + 1))?;
                let m = crate::weave::FEED_ADJUST_MAX;
                p.feed_adjust = n.clamp(-m, m);
            } else if k == "film_edge_adjust" {
                let n: i32 = v
                    .parse()
                    .map_err(|_| format!("line {}: film_edge_adjust must be an integer", i + 1))?;
                p.film_edge_adjust = n.clamp(-FILM_EDGE_ADJUST_MAX, FILM_EDGE_ADJUST_MAX);
            } else if k == "far_guard_adjust" {
                let n: i32 = v
                    .parse()
                    .map_err(|_| format!("line {}: far_guard_adjust must be an integer", i + 1))?;
                p.far_guard_adjust = n.clamp(-FAR_GUARD_ADJUST_MAX, FAR_GUARD_ADJUST_MAX);
            }
        }
        f.legacy = has_legacy.then_some(legacy);
        Ok(f)
    }

    pub fn to_toml(&self) -> String {
        let mut s = format!(
            "# OpenDTF printer settings, one section per printer profile.\n\
             # max_travel is written by Measure… (last clear position before the\n\
             # far-end sensor, minus 30 counts); print jobs never go above\n\
             # min(max_travel, {TRAVEL_CEILING}). feed_adjust is the feed calibration,\n\
             # hundredths of a percent; film_edge_adjust the film edge to print\n\
             # start and far_guard_adjust the far-side film guard, tenths of\n\
             # a mm on the printer profile's;\n\
             # start, tenths of a mm (Settings › Printers › Calibration).\n"
        );
        if let Some(l) = self.legacy {
            s.push_str(&format!(
                "max_travel = {}\nfeed_adjust = {}\n",
                l.max_travel, l.feed_adjust
            ));
        }
        for (k, p) in &self.printers {
            s.push_str(&format!(
                "\n[printers.\"{k}\"]\nmax_travel = {}\nfeed_adjust = {}\nfilm_edge_adjust = {}\nfar_guard_adjust = {}\n",
                p.max_travel, p.feed_adjust, p.film_edge_adjust, p.far_guard_adjust
            ));
        }
        s
    }

    /// Load from `path`. A missing file has no values.
    pub fn load_from(path: &Path) -> Result<Self, String> {
        match std::fs::read_to_string(path) {
            Ok(s) => Self::parse(&s).map_err(|e| format!("{}: {e}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(format!("{}: {e}", path.display())),
        }
    }

    pub fn save_to(&self, path: &Path) -> Result<(), String> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        // Write a temporary file and rename, so a crash never leaves half a file.
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, self.to_toml()).map_err(|e| format!("{}: {e}", tmp.display()))?;
        std::fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRO: &str = "m1630-pro";
    const ORIGINAL: &str = "m1630";

    fn tmp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "opendtf-profile-test-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join(FILE_NAME)
    }

    #[test]
    fn default_is_the_colorbox_proven_travel() {
        let p = PrinterProfile::default();
        assert_eq!(p.max_travel, 13_600);
        assert_eq!(p.effective_max_travel(), 13_600);
        assert_eq!(p.limits().max_target, 13_600);
        assert_eq!(p.limits().min_target, 40);
    }

    #[test]
    fn effective_limit_is_clamped_to_the_ceiling() {
        let at = |max_travel| PrinterProfile {
            max_travel,
            feed_adjust: 0,
            film_edge_adjust: 0,
            far_guard_adjust: 0,
        };
        assert_eq!(at(13_786).effective_max_travel(), 13_786);
        assert_eq!(at(99_999).effective_max_travel(), 13_900);
        assert_eq!(at(99_999).limits().max_target, TRAVEL_CEILING);
        // A tiny value only shrinks the range (never below min_target).
        assert_eq!(at(5).effective_max_travel(), 40);
    }

    #[test]
    fn parses_and_round_trips() {
        let f = PrinterFile::parse(
            "# hi\n\n[printers.\"m1630-pro\"]\nmax_travel = 13_786  # calibrated\nfoo = 1\n\
             [printers.\"m1630\"]\nfeed_adjust = -35\n",
        )
        .unwrap();
        assert_eq!(f.get(PRO).max_travel, 13_786);
        assert_eq!(
            f.get(ORIGINAL),
            PrinterProfile {
                max_travel: 13_600,
                feed_adjust: -35,
                film_edge_adjust: 0,
                far_guard_adjust: 0
            }
        );
        assert_eq!(f.get("file:other"), PrinterProfile::default());
        assert_eq!(PrinterFile::parse(&f.to_toml()).unwrap(), f);
        assert_eq!(PrinterFile::parse("").unwrap(), PrinterFile::default());
        assert!(PrinterFile::parse("max_travel = lots").is_err());
        assert!(PrinterFile::parse("max_travel = -3").is_err());
        assert!(PrinterFile::parse("max_travel").is_err());
        assert!(PrinterFile::parse("[other]").is_err());
        // The feed calibration is clamped to ±1 %.
        let c = |s: &str| PrinterFile::parse(s).unwrap().get(PRO).feed_adjust;
        assert_eq!(c("[printers.\"m1630-pro\"]\nfeed_adjust = 900"), 100);
        assert_eq!(c("[printers.\"m1630-pro\"]\nfeed_adjust = -900"), -100);
    }

    /// Each printer keeps its own travel and feed calibration: changing the
    /// original's leaves the Pro's alone, and the other way round.
    #[test]
    fn each_printer_keeps_its_own_values() {
        let path = tmp("own");
        PrinterProfile::update_at(&path, PRO, |p| p.max_travel = 13_786).unwrap();
        PrinterProfile::update_at(&path, ORIGINAL, |p| p.feed_adjust = 40).unwrap();
        PrinterProfile::update_at(&path, PRO, |p| p.feed_adjust = -900).unwrap();
        let f = PrinterFile::load_from(&path).unwrap();
        assert_eq!(
            f.get(PRO),
            PrinterProfile {
                max_travel: 13_786,
                feed_adjust: -100,
                film_edge_adjust: 0,
                far_guard_adjust: 0
            }
        );
        assert_eq!(
            f.get(ORIGINAL),
            PrinterProfile {
                max_travel: 13_600,
                feed_adjust: 40,
                film_edge_adjust: 0,
                far_guard_adjust: 0
            }
        );
        // Reset one: the other's stays.
        PrinterProfile::update_at(&path, ORIGINAL, |p| *p = PrinterProfile::default()).unwrap();
        let f = PrinterFile::load_from(&path).unwrap();
        assert_eq!(f.get(ORIGINAL), PrinterProfile::default());
        assert_eq!(f.get(PRO).max_travel, 13_786);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    /// A pre-1.12 file's computer-wide values apply as before until a
    /// printer is chosen, then belong to that printer only.
    #[test]
    fn computer_wide_values_move_to_the_chosen_printer() {
        let path = tmp("migrate");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "max_travel = 13750\nfeed_adjust = 25\n").unwrap();
        let old = PrinterProfile {
            max_travel: 13_750,
            feed_adjust: 25,
            film_edge_adjust: 0,
            far_guard_adjust: 0,
        };
        let f = PrinterFile::load_from(&path).unwrap();
        assert_eq!((f.get(PRO), f.get(ORIGINAL)), (old, old));
        assert!(migrate_to(&path, ORIGINAL).unwrap());
        let f = PrinterFile::load_from(&path).unwrap();
        assert_eq!(f.legacy, None);
        assert_eq!(f.get(ORIGINAL), old);
        assert_eq!(f.get(PRO), PrinterProfile::default());
        // Only once.
        assert!(!migrate_to(&path, PRO).unwrap());
        // Saving a printer's values also moves them (never lost).
        std::fs::write(&path, "max_travel = 13750\n").unwrap();
        PrinterProfile::update_at(&path, PRO, |p| p.feed_adjust = 10).unwrap();
        let f = PrinterFile::load_from(&path).unwrap();
        assert_eq!(
            f.get(PRO),
            PrinterProfile {
                max_travel: 13_750,
                feed_adjust: 10,
                film_edge_adjust: 0,
                far_guard_adjust: 0
            }
        );
        // Over the ceiling in the file: stored as is, clamped when used.
        std::fs::write(&path, "[printers.\"m1630-pro\"]\nmax_travel = 14200\n").unwrap();
        let p = PrinterFile::load_from(&path).unwrap().get(PRO);
        assert_eq!((p.max_travel, p.effective_max_travel()), (14_200, 13_900));
        // Garbage: an error (load() then falls back to the default).
        std::fs::write(&path, "max_travel = ???\n").unwrap();
        assert!(PrinterFile::load_from(&path).is_err());
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    /// The film edge adjustment: per printer, kept, clamped to ±20 mm.
    #[test]
    fn the_film_edge_adjustment_is_per_printer_and_clamped() {
        let path = tmp("film-edge");
        PrinterProfile::update_at(&path, PRO, |p| p.film_edge_adjust = 15).unwrap();
        PrinterProfile::update_at(&path, ORIGINAL, |p| p.film_edge_adjust = -9_999).unwrap();
        let f = PrinterFile::load_from(&path).unwrap();
        assert_eq!(f.get(PRO).film_edge_adjust, 15);
        assert_eq!(f.get(ORIGINAL).film_edge_adjust, -FILM_EDGE_ADJUST_MAX);
        assert_eq!(PrinterFile::parse(&f.to_toml()).unwrap(), f);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    /// The far guard adjustment: per printer, kept, clamped; an old file
    /// without it reads 0 (the profile's guard).
    #[test]
    fn the_far_guard_adjustment_is_per_printer_and_old_files_read_zero() {
        let path = tmp("far-guard");
        PrinterProfile::update_at(&path, PRO, |p| p.far_guard_adjust = -125).unwrap();
        let f = PrinterFile::load_from(&path).unwrap();
        assert_eq!(f.get(PRO).far_guard_adjust, -125);
        assert_eq!(f.get(ORIGINAL).far_guard_adjust, 0);
        assert_eq!(PrinterFile::parse(&f.to_toml()).unwrap(), f);
        let old =
            PrinterFile::parse("[printers.\"m1630-pro\"]\nmax_travel = 13900\nfeed_adjust = 0\n")
                .unwrap();
        assert_eq!(old.get(PRO).far_guard_adjust, 0);
        let c = PrinterFile::parse("[printers.\"m1630-pro\"]\nfar_guard_adjust = 9999\n").unwrap();
        assert_eq!(c.get(PRO).far_guard_adjust, FAR_GUARD_ADJUST_MAX);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn the_keys_are_the_printer_profiles() {
        assert_eq!(crate::model::PrinterModel::Pro.key(), PRO);
        assert_eq!(crate::model::PrinterModel::Original.key(), ORIGINAL);
    }

    #[test]
    fn lives_next_to_the_startup_script() {
        if let (Some(p), Some(s)) = (
            PrinterProfile::default_path(),
            crate::startup::default_script_path(),
        ) {
            assert_eq!(p.parent(), s.parent());
            assert_eq!(p.file_name().unwrap(), FILE_NAME);
        }
    }
}
