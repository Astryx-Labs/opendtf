//! Calibrated printer settings (`printer.toml`, next to the start-up script).
//!
//! Today it holds one value: `max_travel`, the highest carriage target a
//! print job may use. It is written only by `opendtf travel-test` (which
//! finds the far-end stop sensor and backs off a margin) and read by the CLI,
//! the app and `Printer::open`. A missing or unreadable file means the
//! default ([`DEFAULT_MAX_TRAVEL`] = 13 600, from the user's Colorbox prints). Whatever the file says,
//! the effective limit never exceeds [`TRAVEL_CEILING`] (13 900).
//!
//! Format (a tiny TOML subset, `key = integer` lines, `#` comments):
//!
//! ```text
//! # written by opendtf travel-test
//! max_travel = 13786
//! ```

use std::path::{Path, PathBuf};

use crate::motion::{DEFAULT_MAX_TRAVEL, Limits, TRAVEL_CEILING, print_limits};

/// File name, in the directory of [`crate::startup::default_script_path`].
pub const FILE_NAME: &str = "printer.toml";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PrinterProfile {
    /// Highest carriage target (encoder counts) a print job may command, as
    /// stored. Use [`Self::effective_max_travel`] for the clamped value.
    pub max_travel: i32,
}

impl Default for PrinterProfile {
    fn default() -> Self {
        Self {
            max_travel: DEFAULT_MAX_TRAVEL,
        }
    }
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

    pub fn parse(s: &str) -> Result<Self, String> {
        let mut p = Self::default();
        for (i, line) in s.lines().enumerate() {
            let line = line.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let (k, v) = line
                .split_once('=')
                .ok_or_else(|| format!("line {}: expected `key = value`", i + 1))?;
            let (k, v) = (k.trim(), v.trim().replace('_', ""));
            // Unknown keys are ignored (forward compatibility).
            if k == "max_travel" {
                let n: i32 = v
                    .parse()
                    .map_err(|_| format!("line {}: max_travel must be an integer", i + 1))?;
                if n <= 0 {
                    return Err(format!("line {}: max_travel must be positive", i + 1));
                }
                p.max_travel = n;
            }
        }
        Ok(p)
    }

    pub fn to_toml(&self) -> String {
        format!(
            "# OpenDTF printer profile. max_travel is written by `opendtf travel-test`\n\
             # (last clear position before the far-end sensor, minus 30 counts).\n\
             # Print jobs never go above min(max_travel, {TRAVEL_CEILING}).\n\
             max_travel = {}\n",
            self.max_travel
        )
    }

    /// Load from `path`. A missing file is the default profile.
    pub fn load_from(path: &Path) -> Result<Self, String> {
        match std::fs::read_to_string(path) {
            Ok(s) => Self::parse(&s).map_err(|e| format!("{}: {e}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(format!("{}: {e}", path.display())),
        }
    }

    /// Load from [`Self::default_path`]. Any problem gives the safe default
    /// (13 000) plus a warning to show.
    pub fn load() -> (Self, Option<String>) {
        let Some(path) = Self::default_path() else {
            return (Self::default(), None);
        };
        match Self::load_from(&path) {
            Ok(p) => (p, None),
            Err(e) => (
                Self::default(),
                Some(format!(
                    "printer profile unreadable ({e}); using the default carriage travel {DEFAULT_MAX_TRAVEL}"
                )),
            ),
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
        let p = PrinterProfile { max_travel: 13_786 };
        assert_eq!(p.effective_max_travel(), 13_786);
        let p = PrinterProfile { max_travel: 99_999 };
        assert_eq!(p.effective_max_travel(), 13_900);
        assert_eq!(p.limits().max_target, TRAVEL_CEILING);
        // A tiny value only shrinks the range (never below min_target).
        let p = PrinterProfile { max_travel: 5 };
        assert_eq!(p.effective_max_travel(), 40);
    }

    #[test]
    fn parses_and_round_trips() {
        let p =
            PrinterProfile::parse("# hi\n\nmax_travel = 13_786  # calibrated\nfoo = 1\n").unwrap();
        assert_eq!(p.max_travel, 13_786);
        assert_eq!(PrinterProfile::parse(&p.to_toml()).unwrap(), p);
        assert_eq!(
            PrinterProfile::parse("").unwrap(),
            PrinterProfile::default()
        );
        assert!(PrinterProfile::parse("max_travel = lots").is_err());
        assert!(PrinterProfile::parse("max_travel = -3").is_err());
        assert!(PrinterProfile::parse("max_travel").is_err());
    }

    #[test]
    fn load_and_save_files() {
        let dir = std::env::temp_dir().join(format!("opendtf-profile-test-{}", std::process::id()));
        let path = dir.join(FILE_NAME);
        let _ = std::fs::remove_dir_all(&dir);
        // Missing file: default.
        assert_eq!(
            PrinterProfile::load_from(&path).unwrap(),
            PrinterProfile::default()
        );
        PrinterProfile { max_travel: 13_500 }
            .save_to(&path)
            .unwrap();
        assert_eq!(PrinterProfile::load_from(&path).unwrap().max_travel, 13_500);
        // Over the ceiling in the file: stored as is, clamped when used.
        std::fs::write(&path, "max_travel = 14200\n").unwrap();
        let p = PrinterProfile::load_from(&path).unwrap();
        assert_eq!((p.max_travel, p.effective_max_travel()), (14_200, 13_900));
        // Garbage: an error (load() then falls back to the default).
        std::fs::write(&path, "max_travel = ???\n").unwrap();
        assert!(PrinterProfile::load_from(&path).is_err());
        let _ = std::fs::remove_dir_all(&dir);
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
