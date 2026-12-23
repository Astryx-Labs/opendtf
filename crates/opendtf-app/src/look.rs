//! The Halftone & knockout panel's model (Halftone tool): the shirt a
//! design prints on, its look (Solid, Halftone, Knockout or Both) and one
//! screen shared by the halftone and the knockout's fade.
//!
//! The look is what the item carries: a halftone ([`Item::halftone`]), a
//! knockout ([`opendtf_rip::edit::Edits::knockout`]), both or neither. The
//! screen (shape, frequency, angle, fade curve) is set once: every change
//! goes to both, so they never disagree (with both on, the halftone screens
//! the knockout's fade itself; see [`crate::screened_edits`]). Projects
//! saved when the two had a screen each are brought together on loading
//! ([`unify_screens`]).
//!
//! The shirt is the knockout's garment and the sheet's garment preview at
//! once: picking one sets both, as one undo step.

use opendtf_rip::knockout::{self, Knockout};

use crate::{Item, State, Tool};

/// What a design looks like on the shirt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    /// As it is: no dots, nothing drops out.
    Solid,
    /// The whole design as dots.
    Halftone,
    /// The shirt color drops out, fading through dots.
    Knockout,
    /// The shirt drops out and the rest prints as dots.
    Both,
}

impl Look {
    pub const ALL: [Look; 4] = [Look::Solid, Look::Halftone, Look::Knockout, Look::Both];

    pub fn of(it: &Item) -> Look {
        match (it.halftone.is_some(), it.edits.knockout.is_some()) {
            (false, false) => Look::Solid,
            (true, false) => Look::Halftone,
            (false, true) => Look::Knockout,
            (true, true) => Look::Both,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Look::Solid => "Solid",
            Look::Halftone => "Halftone",
            Look::Knockout => "Knockout",
            Look::Both => "Both",
        }
    }

    /// The one line under the Look control.
    pub fn caption(self) -> &'static str {
        match self {
            Look::Solid => "The design prints as it is: no dots, nothing drops out.",
            Look::Halftone => "The whole design prints as dots. Nothing drops out.",
            Look::Knockout => {
                "The shirt color drops out and fades through dots. The rest prints solid."
            }
            Look::Both => "The shirt drops out and the rest prints as dots.",
        }
    }

    /// It has a halftone.
    pub fn halftone(self) -> bool {
        matches!(self, Look::Halftone | Look::Both)
    }

    /// It has a knockout (needs a shirt).
    pub fn knockout(self) -> bool {
        matches!(self, Look::Knockout | Look::Both)
    }
}

/// The shirt swatches of the shared garment control
/// ([`crate::garment_ui`]): name and color (`None` = film, no shirt). Any
/// other color is a custom one (the rainbow button's picker).
pub const SHIRTS: [(&str, Option<[u8; 3]>); 5] = [
    ("None (film)", None),
    ("Black", Some(knockout::BLACK)),
    ("White", Some(knockout::WHITE)),
    ("Gray", Some(crate::tools::GARMENTS[2].1)),
    ("Navy", Some(crate::tools::GARMENTS[3].1)),
];

/// Colors closer than this (CIE76 ΔE) to a swatch count as that swatch.
pub const SAME_SHIRT_DE: f32 = 6.0;

/// The swatch `g` is (or is too close to tell apart from).
pub fn preset_near(g: [u8; 3]) -> Option<[u8; 3]> {
    let lab = opendtf_rip::filters::lab(g);
    SHIRTS
        .iter()
        .filter_map(|(_, c)| *c)
        .map(|c| {
            let l = opendtf_rip::filters::lab(c);
            let d = ((lab[0] - l[0]).powi(2) + (lab[1] - l[1]).powi(2) + (lab[2] - l[2]).powi(2))
                .sqrt();
            (c, d)
        })
        .filter(|(_, d)| *d < SAME_SHIRT_DE)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(c, _)| c)
}

/// A shirt's name: a swatch's, else a named garment's (Red), else its hex
/// value.
pub fn shirt_name(g: Option<[u8; 3]>) -> String {
    if let Some((n, _)) = SHIRTS.iter().find(|(_, c)| *c == g) {
        return n.to_string();
    }
    match g {
        Some(g) => crate::tools::GARMENTS
            .iter()
            .find(|(_, c)| *c == g)
            .map(|(n, _)| n.to_string())
            .unwrap_or_else(|| crate::colorpick::to_hex(g)),
        None => String::new(),
    }
}

/// The caption under the shirt swatches.
pub fn shirt_caption(g: Option<[u8; 3]>) -> String {
    match g {
        None => "No shirt: the film look. Knockout needs a shirt.".to_string(),
        Some(_) => format!("{} shirt · also the garment preview", shirt_name(g)),
    }
}

/// Bring an item's two screens together (projects from before the shared
/// screen): with a halftone, its screen and curve win, since that is what
/// the design showed; without one, the knockout's fade keeps its own.
pub fn unify_screens(it: &mut Item) {
    if let (Some(h), Some(k)) = (it.halftone, &mut it.edits.knockout) {
        crate::Halftone::of(&h).set_knockout(k);
    }
}

impl State {
    /// The selected design's look (Solid with nothing selected).
    pub fn look(&self) -> Look {
        self.item().map_or(Look::Solid, Look::of)
    }

    /// The shirt the selected design prints on: its knockout's, else the
    /// garment preview's (`None`: film).
    pub fn shirt(&self) -> Option<[u8; 3]> {
        match self.item() {
            Some(it) => self.shirt_for(it),
            None => self.print.garment,
        }
    }

    /// Set the selected design's look (one undo step). Knockout and Both
    /// need a shirt; the screen is the panel's shared one.
    pub fn set_look(&mut self, look: Look) {
        let Some(i) = self.primary() else {
            self.message = Some("Select a design on the sheet first.".into());
            return;
        };
        if Look::of(&self.items[i]) == look {
            return;
        }
        let shirt = self.shirt();
        if look.knockout() && shirt.is_none() {
            self.message = Some("Pick the shirt first: Knockout drops its color.".into());
            return;
        }
        let sc = self.halftone_shown();
        self.halftone = sc;
        let dpi = self.items[i].edit_dpi();
        self.checkpoint();
        let it = &mut self.items[i];
        if look.halftone() {
            if it.halftone.is_none() {
                it.dots_pinned = false;
            }
            it.halftone = Some(sc.options(dpi));
        } else {
            it.halftone = None;
        }
        it.edits.knockout = match (look.knockout(), shirt) {
            (true, Some(g)) => {
                let mut k = it
                    .edits
                    .knockout
                    .unwrap_or_else(|| Knockout::for_garment(g, dpi));
                k.px_per_inch = dpi;
                sc.set_knockout(&mut k);
                Some(k)
            }
            _ => None,
        };
        self.message = None;
        self.auto_dots();
        self.pump_proc();
    }

    /// Footer → Remove: the halftone and the knockout go (one undo step).
    pub fn remove_look(&mut self) {
        if self.look() == Look::Solid {
            return;
        }
        self.set_look(Look::Solid);
        self.message = Some("Halftone and knockout removed. Undo (⌘Z) brings them back.".into());
    }

    /// Pick the shirt: the selected design's knockout drops this color and
    /// the sheet previews on it (`None`: film; a knockout then goes, as
    /// there's no shirt color to drop). One undo step.
    pub fn set_shirt(&mut self, g: Option<[u8; 3]>) {
        self.set_shirt_live(g, true);
    }

    /// [`Self::set_shirt`] during a drag (the color picker): one undo step
    /// per drag.
    pub fn set_shirt_live(&mut self, g: Option<[u8; 3]>, done: bool) {
        let sel = self.primary();
        let ko = sel.and_then(|i| self.items[i].edits.knockout);
        let item_changes = match (ko, g) {
            (Some(k), Some(g)) => k.garment != g,
            (Some(_), None) => true,
            (None, _) => false,
        };
        if let Some(g) = g
            && done
        {
            self.remember_shirt(g);
        }
        if self.print.garment == g && !item_changes {
            if done {
                self.editing = false;
            }
            return;
        }
        let fresh = !self.editing;
        self.slide(done);
        if fresh && let Some(u) = self.undo.last_mut() {
            u.label = Some("Shirt");
        }
        self.print.garment = g;
        // The step above holds the sheet as it was.
        self.sheet_base = self.sheet_now();
        if let Some(i) = sel {
            let dpi = self.items[i].edit_dpi();
            let it = &mut self.items[i];
            match g {
                Some(g) => {
                    if let Some(k) = &mut it.edits.knockout {
                        k.garment = g;
                        k.px_per_inch = dpi;
                    }
                }
                None if it.edits.knockout.is_some() => {
                    it.edits.knockout = None;
                    self.message = Some(
                        "Film has no shirt color to drop: the knockout is off. Undo (⌘Z) brings it back."
                            .into(),
                    );
                }
                None => {}
            }
        }
        self.request_proofs();
        self.auto_dots();
        if done {
            self.settle.cancel();
            self.pump_proc();
        } else {
            self.pump_live();
        }
    }

    /// The Fade curve's preset `i` ([`opendtf_rip::art_halftone::FadeCurve::PRESETS`]).
    pub fn set_curve_preset(&mut self, i: usize) {
        let c = opendtf_rip::art_halftone::FadeCurve::PRESETS[i.min(3)].1;
        self.halftone_live(true, |h| h.curve = c);
    }

    /// "Open White settings": leave the tool for the sheet's White section.
    pub fn open_white_settings(&mut self) {
        self.set_tool(Tool::Select);
        self.collapsed[2] = false;
    }

    /// The finest frequency the LPI test sheet held, when the shown screen
    /// is finer (the Screen section warns).
    pub fn finer_than_tested(&self) -> Option<f32> {
        let held = self.prefs.prefs.lpi_held?;
        let h = self.halftone_shown();
        (self.look() != Look::Solid && h.pattern != crate::FM && h.lpi > held + 0.5).then_some(held)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Item;
    use opendtf_rip::art_halftone::{FadeCurve, Pattern};
    use opendtf_rip::knockout::Screen;

    /// A ramp from black to white, opaque, 200 × 100 px over 2 × 1 in.
    fn state() -> State {
        let mut s = State::default();
        let img = image::RgbaImage::from_fn(200, 100, |x, _| {
            let v = (x * 255 / 199) as u8;
            image::Rgba([v, v, v, 255])
        });
        s.items.push(Item::new("ramp.png", img, 50.8));
        s.tool = Tool::Halftone;
        s.select(Some(0));
        s
    }

    #[test]
    fn the_look_sets_the_halftone_and_the_knockout_with_one_screen() {
        let mut s = state();
        assert_eq!(s.look(), Look::Solid);
        // No shirt yet: Knockout and Both wait for one.
        s.set_look(Look::Knockout);
        assert_eq!(s.look(), Look::Solid);
        assert!(s.message.as_deref().unwrap_or("").contains("shirt"));
        s.set_look(Look::Halftone);
        assert_eq!(s.look(), Look::Halftone);
        s.halftone_live(true, |h| {
            h.pattern = 1;
            h.lpi = 28.0;
            h.angle = 45.0;
            h.curve = FadeCurve::SOFT;
        });
        s.set_shirt(Some(knockout::BLACK));
        let steps = s.undo.len();
        s.set_look(Look::Both);
        assert_eq!(s.undo.len(), steps + 1, "one undo step");
        let it = &s.items[0];
        let (h, k) = (it.halftone.unwrap(), it.edits.knockout.unwrap());
        assert_eq!(h.pattern, Pattern::Ellipse);
        assert_eq!(k.garment, knockout::BLACK);
        assert_eq!(
            k.screen,
            Screen::Halftone {
                pattern: Pattern::Ellipse,
                lpi: 28.0,
                angle_deg: 45.0
            },
            "the knockout's fade uses the same screen"
        );
        assert_eq!(k.curve, FadeCurve::SOFT);
        // A screen change goes to both, in one step.
        let steps = s.undo.len();
        s.halftone_live(true, |h| h.pattern = crate::FM);
        assert_eq!(s.undo.len(), steps + 1);
        let it = &s.items[0];
        assert!(it.halftone.unwrap().fm);
        assert_eq!(it.edits.knockout.unwrap().screen, Screen::Diffusion);
        // Knockout only keeps the screen; Solid takes both off.
        s.set_look(Look::Knockout);
        assert!(s.items[0].halftone.is_none());
        assert_eq!(s.halftone_shown().pattern, crate::FM);
        s.remove_look();
        assert_eq!(s.look(), Look::Solid);
        // Undo walks back through them.
        assert!(s.undo());
        assert_eq!(s.look(), Look::Knockout);
        assert!(s.undo());
        assert_eq!(s.look(), Look::Both);
    }

    #[test]
    fn the_shirt_drives_the_knockout_and_the_garment_preview_as_one_step() {
        let mut s = state();
        s.set_shirt(Some(knockout::WHITE));
        assert_eq!(s.print.garment, Some(knockout::WHITE));
        s.set_look(Look::Knockout);
        assert_eq!(s.items[0].edits.knockout.unwrap().garment, knockout::WHITE);
        let steps = s.undo.len();
        let navy = SHIRTS[4].1;
        s.set_shirt(navy);
        assert_eq!(s.undo.len(), steps + 1, "one step");
        assert_eq!(s.undo_title(), "Undo Shirt");
        assert_eq!(s.print.garment, navy);
        assert_eq!(s.items[0].edits.knockout.unwrap().garment, navy.unwrap());
        assert_eq!(shirt_caption(navy), "Navy shirt · also the garment preview");
        // Nothing else turned into a second step.
        s.sheet_changed();
        assert_eq!(s.undo.len(), steps + 1);
        assert!(s.undo());
        assert_eq!(s.print.garment, Some(knockout::WHITE));
        assert_eq!(s.items[0].edits.knockout.unwrap().garment, knockout::WHITE);
        // Film: the knockout goes (undoable).
        s.set_shirt(None);
        assert_eq!(s.look(), Look::Solid);
        assert_eq!(s.print.garment, None);
        assert!(s.undo());
        assert_eq!(s.look(), Look::Knockout);
        // A picked color is remembered; dragging the picker is one step.
        let steps = s.undo.len();
        for v in [10u8, 20, 30] {
            s.set_shirt_live(Some([v, 40, 90]), false);
        }
        s.set_shirt_live(Some([30, 40, 90]), true);
        assert_eq!(s.undo.len(), steps + 1);
        assert_eq!(s.prefs.prefs.recent_shirts[0], [30, 40, 90]);
        assert_eq!(
            shirt_caption(Some([30, 40, 90])),
            "#1E285A shirt · also the garment preview"
        );
    }

    #[test]
    fn the_eyedropper_picks_the_shirt_from_the_sheet() {
        let mut s = state();
        let pick = |s: &mut State, u: f32| {
            s.close_picker();
            s.toggle_picker(crate::colorpick::ColorTarget::Knockout);
            s.toggle_picker_dropper();
            s.picker_sample(0, u, 0.5);
        };
        pick(&mut s, 0.995);
        assert_eq!(s.tools.pick, crate::tools::Pick::None);
        let g = s.print.garment.expect("picked");
        assert!(g[0] > 240, "{g:?}");
        s.set_look(Look::Knockout);
        pick(&mut s, 0.002);
        let k = s.items[0].edits.knockout.unwrap();
        assert!(k.garment[0] < 10, "{:?}", k.garment);
        assert_eq!(s.print.garment, Some(k.garment));
    }

    #[test]
    fn old_projects_with_two_screens_load_into_one() {
        // Saved before the shared screen: a Lines halftone and a Grid
        // knockout fade at different frequencies.
        let json = r#"{
            "name": "old.png", "size_px": [200, 100], "x_mm": 0, "y_mm": 0, "w_mm": 50.8,
            "edits": {"knockout": {"garment": [0, 0, 0], "start": 0.1, "end": 0.4,
                "screen": {"kind": "halftone", "pattern": "grid", "lpi": 25.0, "angle_deg": 45.0},
                "px_per_inch": 100.0}},
            "halftone": {"pattern": "lines", "lpi": 40.0, "angle_deg": 10.0, "knockout": true,
                "px_per_inch": 100.0, "from_light": true}
        }"#;
        let f: crate::project::ItemFile = serde_json::from_str(json).unwrap();
        let k = f.edits.knockout.unwrap();
        // "grid" was the square dot: it stays one.
        assert!(matches!(
            k.screen,
            Screen::Halftone {
                pattern: Pattern::Square,
                ..
            }
        ));
        let h = f.halftone.unwrap();
        assert!(!h.fm && h.curve.is_linear(), "new fields default");
        let mut it = Item::new("old.png", image::RgbaImage::new(200, 100), 50.8);
        it.edits = f.edits;
        it.halftone = f.halftone;
        unify_screens(&mut it);
        assert_eq!(
            it.edits.knockout.unwrap().screen,
            Screen::Halftone {
                pattern: Pattern::Lines,
                lpi: 40.0,
                angle_deg: 10.0
            },
            "the halftone's screen wins"
        );
        assert_eq!(Look::of(&it), Look::Both);
        // Knockout only: its own fade stays.
        let mut it2 = Item::new("old.png", image::RgbaImage::new(200, 100), 50.8);
        it2.edits.knockout = Some(k);
        unify_screens(&mut it2);
        assert_eq!(it2.edits.knockout.unwrap().screen, k.screen);
    }

    #[test]
    fn the_screen_warns_when_finer_than_the_tested_frequency() {
        let mut s = state();
        s.set_look(Look::Halftone);
        s.halftone_live(true, |h| h.lpi = 55.0);
        assert_eq!(s.finer_than_tested(), None, "nothing tested yet");
        s.prefs.prefs.lpi_held = Some(45.0);
        assert_eq!(s.finer_than_tested(), Some(45.0));
        s.halftone_live(true, |h| h.lpi = 45.0);
        assert_eq!(s.finer_than_tested(), None);
        s.halftone_live(true, |h| {
            h.lpi = 60.0;
            h.pattern = crate::FM;
        });
        assert_eq!(s.finer_than_tested(), None, "FM has no frequency");
    }
}
