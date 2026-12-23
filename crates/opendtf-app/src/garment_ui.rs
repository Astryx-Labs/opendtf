//! The one garment-color control, used by the Preview panel ("On garment"),
//! the Halftone & knockout panel (Shirt) and the customer proof: Film (or
//! none), black, white, gray and navy swatches, a rainbow button that opens
//! the color picker (with its eyedropper and hex field), and the last custom
//! color as one more swatch.
//!
//! The data model stays as it was, in three places that follow each other:
//! * the knockout's shirt is part of a design's edits (undoable, per design);
//! * the preview garment is the sheet's (a sheet setting, undoable as one);
//! * the customer proof keeps its own shirt while its dialog is open.
//!
//! Picking in the knockout panel sets the selected design's knockout shirt
//! and the preview garment (one undo step). Picking in Preview sets the
//! preview garment. Picking in the proof sets the proof's shirt and the
//! preview garment. Selecting a design with a knockout makes the preview
//! garment follow its shirt (no undo step of its own: it's a view), so the
//! three agree unless you deliberately preview a knocked-out design on
//! another shirt.

use rune::{Cursor, El, Shape, canvas_with, el, row};
use rune_kit::Kit;

use crate::State;
use crate::colorpick::{ColorTarget, color_popover, to_hex};
use crate::look::{SHIRTS, preset_near};
use crate::view::{QUICK_TIP, c};
use crate::view_edit::rgb_color;

/// Which control this is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Where {
    /// Preview › On garment: the sheet's preview garment.
    Preview,
    /// Halftone & knockout › Shirt: the selected design's knockout shirt.
    Shirt,
    /// The customer proof's shirt (no film).
    Proof,
}

impl Where {
    fn key(self) -> &'static str {
        match self {
            Where::Preview => "garment",
            Where::Shirt => "ht-shirt",
            Where::Proof => "proof-shirt",
        }
    }
    fn target(self) -> ColorTarget {
        match self {
            Where::Preview => ColorTarget::Garment,
            Where::Shirt => ColorTarget::Knockout,
            Where::Proof => ColorTarget::Proof,
        }
    }
    /// Film (no shirt) is a choice here.
    fn film(self) -> bool {
        self != Where::Proof
    }
}

impl State {
    /// The color the control shows (`None`: film).
    pub fn garment_shown(&self, w: Where) -> Option<[u8; 3]> {
        match w {
            Where::Preview => self.print.garment,
            Where::Shirt => self.shirt(),
            Where::Proof => Some(self.proof.shirt),
        }
    }

    /// A swatch was picked in control `w`.
    pub fn garment_pick(&mut self, w: Where, g: Option<[u8; 3]>) {
        match w {
            Where::Preview => {
                self.set_garment(g);
                if let Some(g) = g {
                    self.remember_shirt(g);
                }
            }
            Where::Shirt => self.set_shirt(g),
            Where::Proof => {
                if let Some(g) = g {
                    self.set_proof_shirt(g, true);
                }
            }
        }
    }

    /// The custom swatch after the rainbow: the shown color when it isn't
    /// one of the swatches, else the last custom color picked.
    /// Colors that match a swatch (or are too close to tell apart) are
    /// that swatch, never a second, look-alike custom one.
    pub fn custom_shirt(&self, w: Where) -> Option<[u8; 3]> {
        match self.garment_shown(w) {
            Some(g) if preset_near(g).is_none() => Some(g),
            _ => self
                .prefs
                .prefs
                .recent_shirts
                .iter()
                .copied()
                .find(|g| preset_near(*g).is_none()),
        }
    }

    /// The swatch the control marks for its color: the color's own, or the
    /// swatch it matches.
    pub fn garment_marked(&self, w: Where) -> Option<[u8; 3]> {
        self.garment_shown(w).map(|g| preset_near(g).unwrap_or(g))
    }

    /// Keep a custom shirt color (not a swatch) as the last one picked.
    pub fn remember_shirt(&mut self, g: [u8; 3]) {
        if preset_near(g).is_none() {
            self.ko_remember(g);
        }
    }

    /// The proof's shirt (the preview garment follows it).
    pub fn set_proof_shirt(&mut self, g: [u8; 3], done: bool) {
        self.proof.shirt = g;
        if self.print.garment != Some(g) {
            self.set_garment(Some(g));
        }
        if done {
            self.remember_shirt(g);
        }
        self.refresh_proof();
    }

    /// The selected design has a knockout: the preview garment follows its
    /// shirt. A view change, so no undo step of its own.
    pub fn follow_knockout_shirt(&mut self) {
        let Some(g) = self
            .item()
            .and_then(|it| it.edits.knockout)
            .map(|k| k.garment)
        else {
            return;
        };
        if self.print.garment == Some(g) {
            return;
        }
        let follow_base = self.sheet_base == self.sheet_now();
        self.print.garment = Some(g);
        if follow_base {
            self.sheet_base = self.sheet_now();
        }
        self.request_proofs();
        self.auto_dots();
    }
}

/// The rainbow button's face: a hue wheel.
fn rainbow(d: f32) -> El {
    canvas_with(move |[w, h], _| {
        let mut sh = Shape::new();
        let r = w.min(h) / 2.0;
        let (cx, cy) = (w / 2.0, h / 2.0);
        let n = 36;
        for i in 0..n {
            let a0 = i as f32 / n as f32 * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
            let a1 =
                (i + 1) as f32 / n as f32 * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
            let rgb = crate::colorpick::hsv_to_rgb(i as f32 * 360.0 / n as f32, 0.85, 1.0);
            sh = sh.fill(
                vec![
                    [cx, cy],
                    [cx + r * a0.cos(), cy + r * a0.sin()],
                    [cx + r * a1.cos(), cy + r * a1.sin()],
                ],
                rgb_color(rgb),
            );
        }
        sh
    })
    .size(d, d)
    .radius(d / 2.0)
    .border(1.0, c(0x4a505c))
}

/// The film swatch: clear with a red slash.
fn film_face(d: f32) -> El {
    canvas_with(move |[w, h], _| {
        let r = w.min(h) / 2.0;
        let (cx, cy) = (w / 2.0, h / 2.0);
        let a = std::f32::consts::FRAC_1_SQRT_2 * (r - 2.0);
        Shape::new().stroke(vec![[cx - a, cy + a], [cx + a, cy - a]], 1.6, c(0xe05a5a))
    })
    .size(d, d)
    .radius(d / 2.0)
    .fill(c(0x2a2d34))
    .border(1.0, c(0x4a505c))
}

fn ring(face: El, d: f32, on: bool) -> El {
    row()
        .size(d + 6.0, d + 6.0)
        .radius((d + 6.0) / 2.0)
        .center()
        .border(
            2.0,
            if on {
                c(0x4c8dff)
            } else {
                c(0x000000).alpha(0.0)
            },
        )
        .hover(c(0x23272f))
        .child(face)
}

fn swatch(key: String, face: El, d: f32, on: bool, label: String) -> El {
    ring(face, d, on)
        .key(key)
        .role("radio")
        .a11y_selected(on)
        .label(label.clone())
        .focusable(true)
        .cursor(Cursor::Pointer)
        .help(label)
        .help_delay(QUICK_TIP)
}

/// The control: `d` is the swatch diameter.
pub fn control(s: &State, k: &Kit, layer: &mut Vec<El>, w: Where, d: f32) -> El {
    let cur = s.garment_marked(w);
    let key = w.key();
    let name = match w {
        Where::Preview => "Preview on garment",
        Where::Shirt => "Shirt",
        Where::Proof => "Proof shirt",
    };
    let mut r = row()
        .key(key)
        .role("radiogroup")
        .label(name)
        .gap(4.0)
        .center_y();
    for (n, (sname, rgb)) in SHIRTS.iter().copied().enumerate() {
        if rgb.is_none() && !w.film() {
            continue;
        }
        let face = match rgb {
            Some(g) => el()
                .size(d, d)
                .radius(d / 2.0)
                .fill(rgb_color(g))
                .border(1.0, c(0x4a505c)),
            None => film_face(d),
        };
        let label = match (rgb, w) {
            (None, Where::Preview) => "Film: the artwork on the film, no garment".to_string(),
            (None, _) => "None (film): no shirt, the film look".to_string(),
            (Some(_), Where::Preview) => format!("Preview on {}", sname.to_lowercase()),
            (Some(_), _) => format!("{sname} shirt"),
        };
        r = r.child(
            swatch(format!("{key}-{n}"), face, d, cur == rgb, label)
                .on_press(move |s: &mut State| s.garment_pick(w, rgb)),
        );
    }
    let target = w.target();
    let open = s.picker.as_ref().is_some_and(|p| p.target == target);
    let trigger = swatch(
        format!("{key}-rainbow"),
        rainbow(d),
        d,
        open,
        "Any color: the color picker, with an eyedropper for the sheet and a hex field".to_string(),
    )
    .role("button")
    .on_press(move |s: &mut State| s.toggle_picker(target));
    r = r.child(color_popover(s, k, layer, target, trigger));
    if let Some(g) = s.custom_shirt(w) {
        let face = el()
            .size(d, d)
            .radius(d / 2.0)
            .fill(rgb_color(g))
            .border(1.0, c(0x4a505c));
        r = r.child(
            swatch(
                format!("{key}-custom"),
                face,
                d,
                cur == Some(g),
                format!("Custom shirt color {}", to_hex(g)),
            )
            .on_press(move |s: &mut State| s.garment_pick(w, Some(g))),
        );
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Item;
    use opendtf_rip::knockout::{self, Knockout};

    const RED: [u8; 3] = [0xb3, 0x1b, 0x1b];

    fn state() -> State {
        let mut s = State::default();
        let img = image::RgbaImage::from_fn(200, 100, |x, _| {
            let v = (x * 255 / 199) as u8;
            image::Rgba([v, v, v, 255])
        });
        s.items.push(Item::new("ramp.png", img.clone(), 50.8));
        let mut b = Item::new("other.png", img, 50.8);
        b.x_mm = 80.0;
        s.items.push(b);
        s.select(Some(0));
        s
    }

    /// One color everywhere: the knockout panel's pick is the preview's and
    /// the proof starts from it; one undo step brings both back.
    #[test]
    fn the_three_controls_share_one_color_with_one_undo_step() {
        let mut s = state();
        s.garment_pick(Where::Shirt, Some(knockout::BLACK));
        s.set_look(crate::look::Look::Knockout);
        assert_eq!(s.garment_shown(Where::Preview), Some(knockout::BLACK));
        assert_eq!(s.garment_shown(Where::Shirt), Some(knockout::BLACK));
        let steps = s.undo.len();
        let navy = SHIRTS[4].1;
        s.garment_pick(Where::Shirt, navy);
        assert_eq!(s.undo.len(), steps + 1);
        assert_eq!(s.items[0].edits.knockout.unwrap().garment, navy.unwrap());
        assert_eq!(s.garment_shown(Where::Preview), navy);
        s.open_proof_for(0);
        assert_eq!(
            s.garment_shown(Where::Proof),
            navy,
            "the proof starts from it"
        );
        s.close_proof();
        assert!(s.undo());
        assert_eq!(s.garment_shown(Where::Shirt), Some(knockout::BLACK));
        assert_eq!(s.garment_shown(Where::Preview), Some(knockout::BLACK));
        // Picking in Preview sets the preview garment only.
        s.garment_pick(Where::Preview, Some(knockout::WHITE));
        assert_eq!(s.print.garment, Some(knockout::WHITE));
        assert_eq!(s.items[0].edits.knockout.unwrap().garment, knockout::BLACK);
        // Picking in the proof sets its shirt and the preview garment.
        s.open_proof_for(0);
        s.garment_pick(Where::Proof, Some(RED));
        assert_eq!(s.proof.shirt, RED);
        assert_eq!(s.print.garment, Some(RED));
        assert_eq!(s.items[0].edits.knockout.unwrap().garment, knockout::BLACK);
        assert_eq!(
            s.custom_shirt(Where::Preview),
            Some(RED),
            "red is a custom color"
        );
    }

    /// Selecting a design with a knockout: the preview follows its shirt,
    /// with no undo step of its own.
    #[test]
    fn the_preview_follows_the_selected_design_s_knockout_shirt() {
        let mut s = state();
        let dpi = s.items[1].edit_dpi();
        s.items[1].edits.knockout = Some(Knockout::for_garment(RED, dpi));
        s.garment_pick(Where::Preview, Some(knockout::WHITE));
        let steps = s.undo.len();
        s.select(Some(1));
        assert_eq!(s.print.garment, Some(RED));
        assert_eq!(s.garment_shown(Where::Shirt), Some(RED));
        assert_eq!(s.undo.len(), steps, "no undo step");
        // A design without a knockout leaves the preview as it is.
        s.select(Some(0));
        assert_eq!(s.print.garment, Some(RED));
    }

    /// The last custom color stays as a swatch after a preset is picked.
    #[test]
    fn the_last_custom_color_is_a_swatch() {
        let mut s = state();
        assert_eq!(s.custom_shirt(Where::Shirt), None);
        s.garment_pick(Where::Shirt, Some([30, 40, 90]));
        assert_eq!(s.custom_shirt(Where::Shirt), Some([30, 40, 90]));
        s.garment_pick(Where::Shirt, Some(knockout::WHITE));
        assert_eq!(s.custom_shirt(Where::Shirt), Some([30, 40, 90]));
        assert_eq!(s.custom_shirt(Where::Preview), Some([30, 40, 90]));
        // Presets are never "custom".
        s.garment_pick(Where::Preview, SHIRTS[3].1);
        assert_eq!(s.prefs.prefs.recent_shirts[0], [30, 40, 90]);
    }

    /// A project saved with a red shirt (one of the old swatches) loads as
    /// it was: red is the custom swatch now, and still named Red.
    #[test]
    fn old_projects_with_a_red_shirt_load_unchanged() {
        let img = image::RgbaImage::from_pixel(40, 20, image::Rgba([90, 90, 90, 255]));
        let mut png = Vec::new();
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        use base64::Engine;
        let png = base64::engine::general_purpose::STANDARD.encode(png);
        let text = format!(
            r#"{{"format": "opendtf-project", "version": 1,
                "sheet": {{"print": {{"garment": [179, 27, 27]}}}},
                "items": [{{
                "name": "old.png", "size_px": [40, 20], "x_mm": 0, "y_mm": 0, "w_mm": 40,
                "embedded": {{"png": "{png}"}},
                "edits": {{"knockout": {{"garment": [179, 27, 27], "start": 0.1, "end": 0.4}}}}
            }}]}}"#
        );
        let mut t = crate::project::scratch_state(crate::project::parse(&text).unwrap()).unwrap();
        assert_eq!(t.print.garment, Some(RED));
        assert_eq!(t.items[0].edits.knockout.unwrap().garment, RED);
        t.select(Some(0));
        assert_eq!(t.garment_shown(Where::Shirt), Some(RED));
        assert_eq!(t.custom_shirt(Where::Shirt), Some(RED));
        assert_eq!(crate::look::shirt_name(Some(RED)), "Red");
        // Old preferences: nothing to migrate.
        let p: crate::prefs::Prefs =
            serde_json::from_str(r#"{"recent_shirts": [[179, 27, 27]]}"#).unwrap();
        assert_eq!(p.recent_shirts, vec![RED]);
    }

    /// A custom color that looks like a swatch is that swatch: no second,
    /// look-alike swatch, and the preset is the one marked.
    #[test]
    fn look_alike_custom_colors_are_the_swatch() {
        let navy = SHIRTS[4].1.unwrap();
        assert_eq!(preset_near([0x1d, 0x2b, 0x4a]), Some(navy));
        assert_eq!(preset_near(RED), None);
        let mut s = state();
        s.prefs.prefs.recent_shirts = vec![[0x1d, 0x2b, 0x4a], [0x7a, 0x1f, 0x2b]];
        assert_eq!(s.custom_shirt(Where::Shirt), Some([0x7a, 0x1f, 0x2b]));
        s.garment_pick(Where::Shirt, Some([0x1d, 0x2b, 0x4a]));
        assert_eq!(s.garment_marked(Where::Shirt), Some(navy));
        assert_eq!(s.custom_shirt(Where::Shirt), Some([0x7a, 0x1f, 0x2b]));
        s.prefs.prefs.recent_shirts = vec![[0x1d, 0x2b, 0x4a]];
        assert_eq!(s.custom_shirt(Where::Shirt), None, "no look-alike swatch");
        // Picking a look-alike doesn't put it in the recent colors.
        s.prefs.prefs.recent_shirts.clear();
        s.garment_pick(Where::Preview, Some([0x1e, 0x2a, 0x45]));
        assert!(s.prefs.prefs.recent_shirts.is_empty());
    }

    /// Every swatch is labeled for screen readers.
    #[test]
    fn every_swatch_has_a_label() {
        use rune::{Env, Runtime};
        let mut s = state();
        s.tool = crate::Tool::Halftone;
        s.garment_pick(Where::Shirt, Some(RED));
        let mut rt = Runtime::new(s, crate::view::view, (1440.0, 1400.0), Env::new(true, 1.0));
        for _ in 0..10 {
            rt.frame(1.0 / 60.0);
        }
        let els = rt.elements();
        for key in [
            "ht-shirt-0",
            "ht-shirt-1",
            "ht-shirt-2",
            "ht-shirt-3",
            "ht-shirt-4",
            "ht-shirt-rainbow",
            "ht-shirt-custom",
        ] {
            let e = els
                .iter()
                .find(|e| e.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("no {key}"));
            assert!(
                e.label.as_deref().is_some_and(|l| !l.is_empty()),
                "{key}: {:?}",
                e.label
            );
        }
    }
}
