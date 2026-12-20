//! Preferences (⌘, on macOS; Edit → Settings… elsewhere): defaults for new
//! sheets, the theme, behavior and printer options. Saved as
//! `preferences.json` next to the other settings (the start-up script's
//! folder, see [`crate::project::settings_dir`]). Prices stay in their own
//! `prices.json` (`cost.rs`); the Preferences window edits them too.

use std::path::{Path, PathBuf};
use std::time::Duration;

use rune_kit::NumberFieldState;
use serde::{Deserialize, Serialize};

use crate::State;
use crate::media::Media;
use crate::theme::Theme;

pub const FILE: &str = "preferences.json";

/// Autosave choices, seconds (0 = off).
pub const AUTOSAVE_CHOICES: [(u32, &str); 5] = [
    (60, "Every minute"),
    (120, "Every 2 minutes"),
    (300, "Every 5 minutes"),
    (600, "Every 10 minutes"),
    (0, "Off"),
];

/// Preferences sections (the window's sidebar).
pub const TABS: [&str; 5] = ["Defaults", "Appearance", "Behavior", "Printer", "Costs"];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    /// Media of a new sheet (roll or sheet, width).
    pub media: Media,
    /// Print start margin of a new sheet, mm.
    pub margin_mm: f32,
    /// Display units: inches (true) or millimeters.
    pub inch: bool,
    /// Gap between items (auto-nest, new items), mm.
    pub gap_mm: f32,
    pub theme: Theme,
    /// Crash-recovery autosave interval, seconds; 0 = off.
    pub autosave_secs: u32,
    /// Rulers at launch.
    pub rulers: bool,
    /// Reopen the most recent project at launch.
    pub open_last: bool,
    /// Keep the printer's panel on the ready screen while idle (the panel
    /// keep-alive; off leaves the printer's own screen alone).
    pub keep_alive: bool,
    /// Run a manual cut (no film feed) when the printer's Film Cutting
    /// Switch is pressed. Off by default: the switch is then ignored.
    pub manual_cutter: bool,
    /// The color picker's recent colors, newest first.
    pub recent_colors: Vec<[u8; 3]>,
    /// The color picker's saved swatches.
    pub swatches: Vec<[u8; 3]>,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            media: Media::default(),
            margin_mm: crate::Print::default().margin_mm,
            inch: true,
            gap_mm: 5.0,
            theme: Theme::Dark,
            autosave_secs: crate::project::AUTOSAVE_EVERY.as_secs() as u32,
            rulers: true,
            open_last: false,
            keep_alive: true,
            manual_cutter: false,
            recent_colors: Vec::new(),
            swatches: Vec::new(),
        }
    }
}

impl Prefs {
    pub fn path(dir: &Path) -> PathBuf {
        dir.join(FILE)
    }

    /// The saved preferences, or the defaults (missing or unreadable file).
    pub fn load(dir: &Path) -> Self {
        std::fs::read_to_string(Self::path(dir))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    /// From the settings folder, outside a headless run.
    pub fn load_default() -> Self {
        let headless = std::env::args().any(|a| a.starts_with("--snap"));
        match crate::project::settings_dir() {
            Some(dir) if !headless => Self::load(&dir),
            _ => Self::default(),
        }
    }

    pub fn save(&self, dir: &Path) -> Result<(), String> {
        let t = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        crate::project::write_atomic(&Self::path(dir), t.as_bytes())
    }

    /// `None` = autosave off.
    pub fn autosave(&self) -> Option<Duration> {
        (self.autosave_secs > 0).then(|| Duration::from_secs(self.autosave_secs as u64))
    }
}

/// The Preferences window's state.
#[derive(Debug)]
pub struct PrefsUi {
    pub prefs: Prefs,
    pub open: bool,
    /// Index into [`TABS`].
    pub tab: usize,
    /// Fields: custom roll width, custom sheet W, custom sheet H, margin, gap
    /// (lengths in display units; the margin in mm, as the Output section).
    pub fields: [NumberFieldState; 5],
    /// An open select ("prefs-media", "prefs-autosave").
    pub select: Option<&'static str>,
}

/// Headless review only: `OPENDTF_THEME=light … --snap … --scene NAME`
/// renders any scene in the light theme.
fn snap_theme() -> Option<Theme> {
    let snap = std::env::args().any(|a| a.starts_with("--snap"));
    match std::env::var("OPENDTF_THEME").ok()?.as_str() {
        "light" if snap => Some(Theme::Light),
        "dark" if snap => Some(Theme::Dark),
        _ => None,
    }
}

impl Default for PrefsUi {
    fn default() -> Self {
        Self {
            prefs: Prefs {
                theme: snap_theme().unwrap_or_default(),
                ..Prefs::default()
            },
            open: false,
            tab: 0,
            fields: std::array::from_fn(|_| NumberFieldState::new(None)),
            select: None,
        }
    }
}

/// Field indices.
pub const F_ROLL_W: usize = 0;
pub const F_SHEET_W: usize = 1;
pub const F_SHEET_H: usize = 2;
pub const F_MARGIN: usize = 3;
pub const F_GAP: usize = 4;

impl State {
    /// Apply the defaults to the current (new) sheet: media, start margin,
    /// gap, units and rulers.
    pub fn apply_prefs_defaults(&mut self) {
        let p = self.prefs.prefs.clone();
        self.media = p.media;
        self.set_media(|_| {});
        self.set_print(|pr| pr.margin_mm = p.margin_mm);
        self.spacing_mm = p.gap_mm;
        self.rulers = p.rulers;
        self.set_inch(p.inch);
        self.sync_prefs_fields();
    }

    /// Launch: load the preferences, apply the defaults and (if asked) open
    /// the last project. `dir` = the settings folder.
    pub fn init_prefs(&mut self, dir: &Path) {
        self.prefs.prefs = Prefs::load(dir);
        self.apply_prefs_defaults();
        self.push_keep_alive();
        if self.prefs.prefs.open_last
            && self.project.recovery.is_none()
            && let Some(last) = self.project.recent.first().cloned().filter(|p| p.exists())
        {
            self.open_project(&last);
        }
    }

    pub fn open_prefs(&mut self) {
        self.prefs.open = true;
        self.prefs.select = None;
        self.sync_prefs_fields();
    }

    pub fn close_prefs(&mut self) {
        self.prefs.open = false;
        self.prefs.select = None;
    }

    /// Change the preferences and save them.
    pub fn set_prefs(&mut self, f: impl FnOnce(&mut Prefs)) {
        f(&mut self.prefs.prefs);
        self.push_keep_alive();
        self.sync_prefs_fields();
        if let Some(dir) = self.project.dir.clone()
            && let Err(e) = self.prefs.prefs.save(&dir)
        {
            self.message = Some(format!("Couldn't save preferences: {e}"));
        }
    }

    /// Tell the printer service whether to keep the panel alive and whether
    /// the Film Cutting Switch may cut.
    fn push_keep_alive(&mut self) {
        if let Ok(mut d) = self.device.lock() {
            d.keep_alive = self.prefs.prefs.keep_alive;
            d.manual_cutter = self.prefs.prefs.manual_cutter;
        }
    }

    pub fn sync_prefs_fields(&mut self) {
        let p = &self.prefs.prefs;
        let len = |mm: f32| Some(self.to_unit(mm) as f64);
        let vals = [
            len(p.media.roll_custom_mm),
            len(p.media.sheet_custom[0]),
            len(p.media.sheet_custom[1]),
            Some(p.margin_mm as f64),
            len(p.gap_mm),
        ];
        for (f, v) in self.prefs.fields.iter_mut().zip(vals) {
            if !f.is_focused() && !f.is_scrubbing() {
                f.set_value(v.map(|v| (v * 100.0).round() / 100.0));
            }
        }
    }

    /// A Preferences field was committed (see the `F_*` indices).
    pub fn commit_prefs_field(&mut self, i: usize, v: Option<f64>) {
        let Some(v) = v.filter(|v| v.is_finite()) else {
            self.sync_prefs_fields();
            return;
        };
        let mm = self.from_unit(v as f32);
        self.set_prefs(|p| match i {
            F_ROLL_W => p.media.roll_custom_mm = mm.max(10.0),
            F_SHEET_W => p.media.sheet_custom[0] = mm.max(10.0),
            F_SHEET_H => p.media.sheet_custom[1] = mm.max(10.0),
            F_MARGIN => p.margin_mm = (v as f32).clamp(0.0, 150.0),
            _ => p.gap_mm = mm.clamp(0.0, 100.0),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::MediaKind;
    use crate::project::tests::temp_dir;

    fn custom() -> Prefs {
        Prefs {
            media: Media {
                kind: MediaKind::Sheet,
                sheet_preset: 0,
                ..Media::default()
            },
            margin_mm: 80.0,
            inch: false,
            gap_mm: 3.0,
            theme: Theme::Light,
            autosave_secs: 300,
            rulers: false,
            open_last: true,
            keep_alive: false,
            manual_cutter: true,
            recent_colors: vec![[1, 2, 3], [250, 0, 9]],
            swatches: vec![[16, 32, 64]],
        }
    }

    #[test]
    fn prefs_round_trip() {
        let dir = temp_dir("prefs");
        let p = custom();
        p.save(&dir).unwrap();
        assert_eq!(Prefs::load(&dir), p);
        // A missing file is the defaults; an old file missing keys too.
        assert_eq!(Prefs::load(&temp_dir("prefs-none")), Prefs::default());
        std::fs::write(Prefs::path(&dir), r#"{"theme":"system"}"#).unwrap();
        let old = Prefs::load(&dir);
        assert_eq!(old.theme, Theme::System);
        assert_eq!(old.margin_mm, Prefs::default().margin_mm);
        assert_eq!(Prefs::default().autosave(), Some(Duration::from_secs(120)));
        assert_eq!(
            Prefs {
                autosave_secs: 0,
                ..Prefs::default()
            }
            .autosave(),
            None
        );
    }

    #[test]
    fn defaults_apply_to_new_sheets() {
        let mut s = State::default();
        s.prefs.prefs = custom();
        s.apply_prefs_defaults();
        assert_eq!(s.media.kind, MediaKind::Sheet);
        assert_eq!(s.roll_mm, 210.0); // A4 portrait
        assert_eq!(s.print.margin_mm, 80.0);
        assert_eq!(s.spacing_mm, 3.0);
        assert!(!s.inch && !s.rulers);
        // File → New starts from the defaults again.
        s.set_media(|m| m.kind = MediaKind::Roll);
        s.set_print(|p| p.margin_mm = 120.0);
        s.spacing_mm = 9.0;
        s.new_project();
        assert_eq!(s.media.kind, MediaKind::Sheet);
        assert_eq!(s.print.margin_mm, 80.0);
        assert_eq!(s.spacing_mm, 3.0);
        assert!(!s.is_dirty());
    }

    #[test]
    fn keep_alive_reaches_the_printer_service() {
        let mut s = State::default();
        s.set_prefs(|p| p.keep_alive = false);
        assert!(!s.device.lock().unwrap().keep_alive);
        s.set_prefs(|p| p.keep_alive = true);
        assert!(s.device.lock().unwrap().keep_alive);
        // The manual cutter is off unless switched on.
        assert!(!Prefs::default().manual_cutter);
        assert!(!s.device.lock().unwrap().manual_cutter);
        s.set_prefs(|p| p.manual_cutter = true);
        assert!(s.device.lock().unwrap().manual_cutter);
    }

    #[test]
    fn fields_commit_in_display_units() {
        let mut s = State::default();
        s.set_inch(true);
        s.commit_prefs_field(F_GAP, Some(0.25));
        assert!((s.prefs.prefs.gap_mm - 6.35).abs() < 1e-3);
        s.commit_prefs_field(F_MARGIN, Some(500.0));
        assert_eq!(s.prefs.prefs.margin_mm, 150.0);
        s.commit_prefs_field(F_ROLL_W, Some(24.0));
        assert!((s.prefs.prefs.media.roll_custom_mm - 609.6).abs() < 1e-3);
    }
}
