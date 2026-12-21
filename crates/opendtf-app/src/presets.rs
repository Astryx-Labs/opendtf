//! Named print presets: the ink, white, color and output settings (never
//! the layout), picked from the Output section's "Preset" menu.
//!
//! Three built-ins ship with the app; the user's own are kept in
//! `print-presets.json` next to the app settings.

use std::path::{Path, PathBuf};

use opendtf_protocol::weave::WhiteVolume;
use rune::TextEdit;
use serde::{Deserialize, Serialize};

use crate::project::{ColorFile, write_atomic};
use crate::{Print, State};

const FILE: &str = "print-presets.json";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Preset {
    pub name: String,
    /// Ink, white and output settings.
    pub print: Print,
    /// Color settings; `None` leaves color management as it is (built-ins:
    /// the printer profile is the user's own).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<ColorFile>,
    /// Shipped with the app: can't be renamed or deleted.
    #[serde(skip)]
    pub builtin: bool,
}

/// The built-in presets.
pub fn builtins() -> Vec<Preset> {
    let standard = Print::default();
    let preset = |name: &str, print: Print| Preset {
        name: name.into(),
        print,
        color: None,
        builtin: true,
    };
    vec![
        preset("Standard", standard),
        preset(
            "Dark garment · double white",
            Print {
                white_volume: WhiteVolume::Double,
                // A slight choke keeps the white from peeking out at edges.
                inflate_px: -2,
                ..standard
            },
        ),
        preset(
            "Light garment · no white",
            Print {
                white_off: true,
                ..standard
            },
        ),
    ]
}

/// Naming a preset in the menu: a new one, or renaming one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Naming {
    New,
    Rename(usize),
}

pub struct Presets {
    /// Built-ins first, then the user's.
    pub list: Vec<Preset>,
    /// Where the user's presets are stored; `None` = not on disk.
    dir: Option<PathBuf>,
    /// The Preset menu is open.
    pub menu: bool,
    /// The menu asks for a name.
    pub naming: Option<Naming>,
    pub name_edit: TextEdit,
    /// Last error (shown in the menu).
    pub error: Option<String>,
}

impl Default for Presets {
    fn default() -> Self {
        Self {
            list: builtins(),
            dir: None,
            menu: false,
            naming: None,
            name_edit: TextEdit::new(""),
            error: None,
        }
    }
}

impl Presets {
    /// Read the user's presets from `dir` (and save there from now on).
    pub fn load(&mut self, dir: &Path) {
        self.dir = Some(dir.to_path_buf());
        let user: Vec<Preset> = std::fs::read_to_string(dir.join(FILE))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        self.list = builtins();
        self.list.extend(user);
    }

    fn save(&mut self) {
        let Some(dir) = &self.dir else { return };
        let user: Vec<&Preset> = self.list.iter().filter(|p| !p.builtin).collect();
        let r = serde_json::to_string_pretty(&user)
            .map_err(|e| e.to_string())
            .and_then(|t| write_atomic(&dir.join(FILE), t.as_bytes()));
        self.error = r.err();
    }

    fn name_taken(&self, name: &str, except: Option<usize>) -> bool {
        self.list
            .iter()
            .enumerate()
            .any(|(i, p)| Some(i) != except && p.name.eq_ignore_ascii_case(name))
    }
}

impl State {
    /// The preset the current settings match, if any.
    pub fn current_preset(&self) -> Option<usize> {
        let color = crate::project::ColorFile::of(&self.color);
        self.presets
            .list
            .iter()
            .position(|p| p.print == self.print && p.color.as_ref().is_none_or(|c| *c == color))
    }

    /// "Standard", or "Custom" when nothing matches.
    pub fn preset_label(&self) -> String {
        self.current_preset()
            .map(|i| self.presets.list[i].name.clone())
            .unwrap_or_else(|| "Custom".into())
    }

    pub fn apply_preset(&mut self, i: usize) {
        let Some(p) = self.presets.list.get(i).cloned() else {
            return;
        };
        self.sheet_batch("Apply preset", |s| {
            s.set_print(|pr| *pr = p.print);
            if let Some(c) = &p.color {
                s.set_color(|cs| c.apply(cs));
            }
        });
        self.presets.menu = false;
        self.message = Some(format!("Preset “{}” applied.", p.name));
    }

    /// Save the current settings as a new preset called `name`.
    pub fn save_preset(&mut self, name: &str) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("Give the preset a name.".into());
        }
        if self.presets.name_taken(name, None) {
            return Err(format!("There is already a preset called “{name}”."));
        }
        self.presets.list.push(Preset {
            name: name.into(),
            print: self.print,
            color: Some(crate::project::ColorFile::of(&self.color)),
            builtin: false,
        });
        self.presets.save();
        Ok(())
    }

    pub fn rename_preset(&mut self, i: usize, name: &str) -> Result<(), String> {
        let name = name.trim();
        match self.presets.list.get(i) {
            None => return Err("No such preset.".into()),
            Some(p) if p.builtin => return Err("Built-in presets can't be renamed.".into()),
            _ => {}
        }
        if name.is_empty() {
            return Err("Give the preset a name.".into());
        }
        if self.presets.name_taken(name, Some(i)) {
            return Err(format!("There is already a preset called “{name}”."));
        }
        self.presets.list[i].name = name.into();
        self.presets.save();
        Ok(())
    }

    pub fn delete_preset(&mut self, i: usize) -> Result<(), String> {
        match self.presets.list.get(i) {
            None => Err("No such preset.".into()),
            Some(p) if p.builtin => Err("Built-in presets can't be deleted.".into()),
            _ => {
                let p = self.presets.list.remove(i);
                self.presets.save();
                self.message = Some(format!("Preset “{}” deleted.", p.name));
                Ok(())
            }
        }
    }

    /// The name field's Save: a new preset or the rename.
    pub fn commit_preset_name(&mut self) {
        let name = self.presets.name_edit.text.clone();
        let r = match self.presets.naming {
            Some(Naming::New) => self.save_preset(&name),
            Some(Naming::Rename(i)) => self.rename_preset(i, &name),
            None => return,
        };
        match r {
            Ok(()) => {
                self.presets.naming = None;
                self.presets.error = None;
                self.presets.menu = false;
                self.message = Some(format!("Preset “{}” saved.", name.trim()));
            }
            Err(e) => self.presets.error = Some(e),
        }
    }

    /// Start naming (`Save as preset…` or `Rename…`).
    pub fn start_naming(&mut self, n: Naming) {
        let text = match n {
            Naming::New => String::new(),
            Naming::Rename(i) => self
                .presets
                .list
                .get(i)
                .map(|p| p.name.clone())
                .unwrap_or_default(),
        };
        self.presets.name_edit = TextEdit::new(&text);
        self.presets.naming = Some(n);
        self.presets.error = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::tests::temp_dir;

    #[test]
    fn builtins_apply_and_are_recognized() {
        let mut s = State::default();
        assert_eq!(s.preset_label(), "Standard");
        let dark = s
            .presets
            .list
            .iter()
            .position(|p| p.name.starts_with("Dark"))
            .unwrap();
        s.apply_preset(dark);
        assert_eq!(s.print.white_volume, WhiteVolume::Double);
        assert_eq!(s.current_preset(), Some(dark));
        let light = s
            .presets
            .list
            .iter()
            .position(|p| p.name.starts_with("Light"))
            .unwrap();
        s.apply_preset(light);
        assert!(s.print.white_off);
        assert_eq!(s.print.white_volume, WhiteVolume::Normal);
        // Any change is "Custom".
        s.set_print(|p| p.margin_mm = 80.0);
        assert_eq!(s.preset_label(), "Custom");
        // Presets never touch the layout.
        assert!(s.items.is_empty());
    }

    #[test]
    fn light_garment_prints_no_white() {
        let mut s = State::default();
        s.items.push(crate::Item::new(
            "red",
            image::RgbaImage::from_pixel(40, 40, image::Rgba([200, 30, 30, 255])),
            30.0,
        ));
        crate::scenes::render_all_now(&mut s);
        let with = s.items[0].preview.as_ref().unwrap().coverage[4];
        assert!(with > 50.0, "{with}");
        let light = s
            .presets
            .list
            .iter()
            .position(|p| p.name.starts_with("Light"))
            .unwrap();
        s.apply_preset(light);
        crate::scenes::render_all_now(&mut s);
        let p = s.items[0].preview.as_ref().unwrap();
        assert_eq!(p.coverage[4], 0.0);
        assert!(p.coverage[2] > 10.0, "color still prints: {:?}", p.coverage);
    }

    #[test]
    fn user_presets_save_rename_delete_and_persist() {
        let dir = temp_dir("presets");
        let mut s = State::default();
        s.presets.load(&dir);
        s.set_print(|p| {
            p.ink_volume = [10, 0, 0, -10];
            p.margin_mm = 95.0
        });
        s.color.bpc = false;
        s.save_preset("Hoodies").unwrap();
        assert!(s.save_preset("hoodies").is_err(), "names are unique");
        assert!(s.save_preset("  ").is_err());
        let i = s.current_preset().unwrap();
        assert_eq!(s.presets.list[i].name, "Hoodies");
        assert!(
            !s.presets.list[i]
                .color
                .as_ref()
                .unwrap()
                .black_point_compensation
        );
        assert!(s.rename_preset(0, "Mine").is_err(), "built-ins are fixed");
        assert!(s.delete_preset(0).is_err());
        s.rename_preset(i, "Hoodies 2").unwrap();

        // Stored next to the settings: a new session sees it.
        let mut t = State::default();
        t.presets.load(&dir);
        assert_eq!(t.presets.list.len(), builtins().len() + 1);
        let j = t.presets.list.len() - 1;
        assert_eq!(t.presets.list[j].name, "Hoodies 2");
        t.apply_preset(j);
        assert_eq!(t.print.ink_volume, [10, 0, 0, -10]);
        assert_eq!(t.print.margin_mm, 95.0);
        assert!(!t.color.bpc, "color settings come with it");
        t.delete_preset(j).unwrap();
        let mut u = State::default();
        u.presets.load(&dir);
        assert_eq!(u.presets.list.len(), builtins().len());
    }

    #[test]
    fn naming_flow() {
        let mut s = State::default();
        s.set_print(|p| p.mirror = false);
        s.start_naming(Naming::New);
        s.presets.name_edit = TextEdit::new("No mirror");
        s.commit_preset_name();
        assert!(s.presets.naming.is_none() && s.presets.error.is_none());
        assert_eq!(s.preset_label(), "No mirror");
        s.start_naming(Naming::New);
        s.presets.name_edit = TextEdit::new("Standard");
        s.commit_preset_name();
        assert!(s.presets.error.is_some(), "taken names are refused");
    }
}
