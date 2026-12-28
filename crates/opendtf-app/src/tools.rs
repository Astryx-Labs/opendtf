//! State for the image tools of the Adjust panel (curves, levels, color
//! replace, denoise) and the item's Upscale action, plus vector artwork
//! (SVG / PDF) that is re-rasterized when its item is resized.

use std::sync::Arc;

use opendtf_rip::edit::{ColorReplace, Curve, Denoise, Upscale};
use opendtf_rip::knockout::Knockout;
use opendtf_rip::vector::VectorArt;

use crate::{Item, State, edit};

/// What a click on the artwork picks while the Adjust tool is active.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Pick {
    #[default]
    None,
    /// The color to replace.
    ReplaceFrom,
    /// The color it becomes.
    ReplaceTo,
    /// The color picker's eyedropper: a click anywhere on the artwork
    /// picks for this target, whatever the tool.
    Color(crate::colorpick::ColorTarget),
}

/// Panel state of the image tools (not part of the edit stack).
#[derive(Debug, Clone, Copy, Default)]
pub struct ToolState {
    /// Curves channel: 0 = RGB, 1 = red, 2 = green, 3 = blue.
    pub curve_ch: usize,
    /// Levels channel, same numbering.
    pub levels_ch: usize,
    /// The curve point being dragged.
    pub curve_grab: Option<usize>,
    /// The dragged point left the graph: it goes on release.
    pub curve_drop: bool,
    pub pick: Pick,
}

/// Garment colors offered for the preview: name and color.
pub const GARMENTS: [(&str, [u8; 3]); 5] = [
    ("Black", opendtf_rip::knockout::BLACK),
    ("White", opendtf_rip::knockout::WHITE),
    ("Heather gray", [0x9b, 0x9d, 0xa0]),
    ("Navy", [0x1f, 0x2a, 0x44]),
    ("Red", [0xb3, 0x1b, 0x1b]),
];

/// Channel names for the curves and levels selectors.
pub const CHANNELS: [&str; 4] = ["RGB", "R", "G", "B"];

/// A curve point within this distance (normalized) of a press is grabbed.
pub const CURVE_HIT: f32 = 0.045;
/// Dragging a point this far outside the graph removes it.
const CURVE_OUT: f32 = 0.08;

/// Target resolution of "Upscale to 300 dpi".
/// The upscale's resolution steps, ppi: 360 lands exactly on the head's grid
/// (2 dots across, 3 or 4 rows down); 720 is one pixel per dot across.
pub const UPSCALE_TARGETS: [u32; 2] = [360, 720];

impl State {
    /// The selected item's curve for the panel's channel.
    pub fn curve(&self) -> Curve {
        self.item()
            .map(|it| it.edits.adjust.curves[self.tools.curve_ch.min(3)])
            .unwrap_or_default()
    }

    /// A press, drag or release on the curve graph at `(u, v)` (0…1, `v`
    /// up). Press: grab the point under it, or add one; a double press on
    /// an inner point removes it. Drag: move it; out of the graph: remove.
    pub fn curve_drag(&mut self, phase: rune::Phase, u: f32, v: f32, clicks: u32) {
        let ch = self.tools.curve_ch.min(3);
        if self.primary().is_none() {
            return;
        }
        match phase {
            rune::Phase::Down => {
                let mut c = self.curve();
                let hit = c.hit(u, v, CURVE_HIT);
                self.tools.curve_drop = false;
                if clicks >= 2
                    && let Some(i) = hit
                {
                    self.tools.curve_grab = None;
                    if c.remove(i) {
                        self.edit(|e| e.adjust.curves[ch] = c);
                    }
                    return;
                }
                let grab = match hit {
                    Some(i) => Some(i),
                    None => match c.insert(u, v) {
                        Ok(i) => Some(i),
                        Err(i) => i,
                    },
                };
                self.tools.curve_grab = grab;
                self.edit_live(false, |e| e.adjust.curves[ch] = c);
            }
            rune::Phase::Move => {
                let Some(i) = self.tools.curve_grab else {
                    return;
                };
                let mut c = self.curve();
                let inner = i > 0 && i + 1 < c.len();
                let out = !(-CURVE_OUT..=1.0 + CURVE_OUT).contains(&u)
                    || !(-CURVE_OUT..=1.0 + CURVE_OUT).contains(&v);
                if out && inner {
                    // Shown as removed while outside; dropped on release.
                    self.tools.curve_drop = true;
                    return;
                }
                self.tools.curve_drop = false;
                c.move_point(i, u, v);
                self.edit_live(false, |e| e.adjust.curves[ch] = c);
            }
            rune::Phase::Up => {
                let mut c = self.curve();
                if self.tools.curve_drop
                    && let Some(i) = self.tools.curve_grab
                {
                    c.remove(i);
                }
                self.tools.curve_grab = None;
                self.tools.curve_drop = false;
                self.edit_live(true, |e| e.adjust.curves[ch] = c);
            }
        }
    }

    /// The curve as drawn: without a point that's being dragged out.
    pub fn shown_curve(&self) -> Curve {
        let mut c = self.curve();
        if self.tools.curve_drop
            && let Some(i) = self.tools.curve_grab
        {
            c.remove(i);
        }
        c
    }

    /// Start or stop picking a color for color replace.
    pub fn toggle_pick(&mut self, p: Pick) {
        self.tools.pick = if self.tools.pick == p { Pick::None } else { p };
    }

    /// A click on item `i` at `(u, v)` while picking: sample the artwork
    /// without the color replace itself (so re-picking finds the original).
    pub fn pick_replace(&mut self, i: usize, u: f32, v: f32) {
        let Some(it) = self.items.get(i) else { return };
        let e = it.edits.without_color_replace();
        let img = edit::apply_scaled(&it.proxy, &e, it.proxy_scale());
        let Some(c) = edit::sample(&img, u, v) else {
            return;
        };
        self.select(Some(i));
        let pick = self.tools.pick;
        self.tools.pick = Pick::None;
        self.edit(|e| {
            let mut r = e.color_replace.unwrap_or_default();
            match pick {
                Pick::ReplaceTo => r.to = Some(c),
                _ => {
                    if e.color_replace.is_none() {
                        r = ColorReplace {
                            from: c,
                            ..Default::default()
                        };
                    } else {
                        r.from = c;
                    }
                }
            }
            e.color_replace = Some(r);
        });
        self.message = Some(format!(
            "{} #{:02X}{:02X}{:02X}.",
            if pick == Pick::ReplaceTo {
                "Replace with"
            } else {
                "Replacing"
            },
            c[0],
            c[1],
            c[2]
        ));
    }

    /// Turn the selected item's garment knockout on (defaults, the garment
    /// color of `garment`) or off. One undo step.
    pub fn set_knockout(&mut self, garment: Option<[u8; 3]>) {
        let Some(dpi) = self.item().map(|it| it.edit_dpi()) else {
            return;
        };
        // The fade uses the panel's shared screen.
        let sc = self.halftone_shown();
        self.edit(|e| {
            e.knockout = garment.map(|g| {
                let mut k = match e.knockout {
                    Some(k) => Knockout {
                        garment: g,
                        px_per_inch: dpi,
                        ..k
                    },
                    None => Knockout::for_garment(g, dpi),
                };
                sc.set_knockout(&mut k);
                k
            });
        });
        self.auto_dots();
    }

    /// Change the selected item's knockout (live while a slider moves). The
    /// screen follows the item's current resolution.
    pub fn edit_knockout(&mut self, done: bool, f: impl FnOnce(&mut Knockout)) {
        let Some(dpi) = self.item().map(|it| it.edit_dpi()) else {
            return;
        };
        self.edit_live(done, |e| {
            if let Some(k) = &mut e.knockout {
                f(k);
                k.px_per_inch = dpi;
            }
        });
        if done {
            self.auto_dots();
        }
    }

    /// Change the color replace settings (live while a slider moves).
    pub fn edit_replace(&mut self, done: bool, f: impl FnOnce(&mut ColorReplace)) {
        self.edit_live(done, |e| {
            if let Some(r) = &mut e.color_replace {
                f(r);
            }
        });
    }

    /// Denoise on / off.
    pub fn toggle_denoise(&mut self) {
        self.edit(|e| {
            e.denoise = match e.denoise {
                Some(_) => None,
                None => Some(Denoise::default()),
            }
        });
    }

    /// The selected item's resolution without its upscale.
    pub fn base_dpi(&self) -> Option<f32> {
        let it = self.item()?;
        Some(it.dpi() / it.edits.upscale_factor())
    }

    /// Upscale the selected item by `factor` (≤ 1 removes the upscale);
    /// it keeps its print size, so its resolution goes up.
    pub fn set_upscale(&mut self, factor: f32) {
        let Some(it) = self.item() else { return };
        if it.vector.is_some() {
            return;
        }
        let keep = it.edits.upscale.unwrap_or_default();
        self.edit(|e| {
            e.upscale = (factor > 1.0).then_some(Upscale {
                factor,
                target_ppi: None,
                ..keep
            });
        });
        let ppi = self.base_dpi().unwrap_or(0.0);
        self.message = Some(if factor > 1.0 {
            format!(
                "Upscaled {factor:.2}×: {ppi:.0} → {:.0} ppi (non-destructive).",
                ppi * factor
            )
        } else {
            "Upscale removed.".into()
        });
    }

    /// Upscale to `ppi` at the current print size (the 360 / 720 steps).
    pub fn upscale_to_target(&mut self, ppi: u32) {
        let Some(base) = self.base_dpi() else { return };
        let f = (Upscale::factor_for(base, ppi as f32) * 100.0).round() / 100.0;
        if f <= 1.0 {
            self.message = Some(format!(
                "Already {base:.0} ppi: no upscale needed for {ppi}."
            ));
            return;
        }
        if self.item().is_some_and(|it| it.vector.is_some()) {
            return;
        }
        let keep = self
            .item()
            .and_then(|it| it.edits.upscale)
            .unwrap_or_default();
        // One edit (one undo step).
        self.edit(|e| {
            e.upscale = Some(Upscale {
                factor: f,
                target_ppi: Some(ppi),
                ..keep
            });
        });
        self.message = Some(format!(
            "Upscaled {f:.2}×: {base:.0} → {:.0} ppi (non-destructive).",
            base * f
        ));
    }

    /// The design's resampling method (upscale and print step).
    pub fn set_method(&mut self, m: opendtf_rip::resample::Method) {
        if self.item().is_some_and(|it| it.edits.method != m) {
            self.edit(|e| e.method = m);
        }
    }

    /// Upscale options (smoothing, sharpening), live while a slider moves.
    pub fn edit_upscale(&mut self, done: bool, f: impl FnOnce(&mut Upscale)) {
        self.edit_live(done, |e| {
            if let Some(u) = &mut e.upscale {
                f(u);
            }
        });
    }

    /// Vector items: re-rasterize item `i` when its print size changed
    /// enough that the raster isn't [`opendtf_rip::vector::VECTOR_DPI`]
    /// anymore. Returns whether the source changed.
    pub fn refresh_vector(&mut self, i: usize) -> bool {
        let Some(it) = self.items.get(i) else {
            return false;
        };
        let Some(want) = vector_width(it) else {
            return false;
        };
        let have = it.source.width().max(1);
        if (want as f32 / have as f32 - 1.0).abs() < 0.05 {
            return false;
        }
        let Some(v) = it.vector.clone() else {
            return false;
        };
        match v.rasterize(want) {
            Ok(img) => {
                self.items[i].set_source(img);
                true
            }
            Err(e) => {
                self.message = Some(format!("Couldn't re-rasterize {}: {e}", it.name));
                false
            }
        }
    }
}

/// The raster width a vector item needs at its current print size.
pub fn vector_width(it: &Item) -> Option<u32> {
    let v = it.vector.as_ref()?;
    let e = &it.edits;
    // The crop is normalized to the oriented drawing; with an odd number
    // of quarter turns the item's width runs along the drawing's height.
    let frac = e.crop.map_or(1.0, |c| c[2]).max(1e-3);
    let along = it.w_mm / frac;
    let src_w_mm = if e.quarter_turns % 2 == 1 {
        along / v.aspect()
    } else {
        along
    };
    Some(v.raster_width(src_w_mm))
}

/// Open a vector file as an item at its natural size (within `max_w_mm`).
pub fn vector_item(v: VectorArt, max_w_mm: f32) -> Result<Item, String> {
    let w_mm = v.size_mm[0].clamp(5.0, max_w_mm.max(5.0));
    let img = v.rasterize(v.raster_width(w_mm))?;
    let name = v
        .path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut it = Item::new(name, img, w_mm);
    it.vector = Some(Arc::new(v));
    Ok(it)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="192" height="96">
  <rect x="4" y="4" width="184" height="88" rx="12" fill="#1e5ac8"/>
  <circle cx="96" cy="48" r="30" fill="#dc2832"/>
</svg>"##;

    fn svg_state() -> State {
        let dir = std::env::temp_dir().join(format!("opendtf-svg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("badge.svg");
        std::fs::write(&p, SVG).unwrap();
        let mut s = State::default();
        s.add(&[p]);
        s
    }

    #[test]
    fn svg_loads_at_its_size_and_rerasterizes_on_resize() {
        let mut s = svg_state();
        assert_eq!(s.items.len(), 1, "{:?}", s.message);
        let it = &s.items[0];
        assert!(it.vector.is_some());
        assert!((it.w_mm - 50.8).abs() < 0.1);
        assert_eq!(it.source.width(), 1200, "2 in at 600 dpi");
        let before = it.source.clone();
        // Twice as wide: a fresh raster at twice the pixels, still 600 dpi.
        s.set_width(101.6, true);
        let it = &s.items[0];
        assert!(!Arc::ptr_eq(&before, &it.source));
        assert_eq!(it.source.width(), 2400);
        assert_eq!(it.source.height(), 1200);
        // A tiny change keeps the raster.
        let now = it.source.clone();
        s.set_width(102.0, true);
        assert!(Arc::ptr_eq(&now, &s.items[0].source));
        // The working image follows, sharp at the new size.
        for it in &mut s.items {
            it.process_now();
        }
        assert_eq!(s.items[0].image.width(), 2400);
        assert!((s.items[0].dpi() - 597.6).abs() < 5.0);
    }

    #[test]
    fn upscale_raises_the_dpi_and_keeps_the_size() {
        let mut s = State::default();
        let img = image::RgbaImage::from_pixel(300, 200, image::Rgba([90, 120, 160, 255]));
        // 300 px over 100 mm: 76 dpi.
        s.items.push(Item::new("low.png", img, 100.0));
        s.select(Some(0));
        let dpi = s.base_dpi().unwrap();
        assert!((dpi - 76.2).abs() < 0.1);
        s.set_upscale(3.0);
        s.items[0].process_now();
        assert_eq!(s.items[0].image.dimensions(), (900, 600));
        assert_eq!(s.items[0].w_mm, 100.0);
        assert!((s.items[0].dpi() - 228.6).abs() < 0.5);
        assert!((s.base_dpi().unwrap() - dpi).abs() < 0.01);
        s.upscale_to_target(360);
        s.items[0].process_now();
        assert!(
            (s.items[0].dpi() - 360.0).abs() < 3.0,
            "{}",
            s.items[0].dpi()
        );
        assert_eq!(s.items[0].edits.upscale.unwrap().target_ppi, Some(360));
        s.set_upscale(1.0);
        assert!(s.items[0].edits.upscale.is_none());
        assert!(s.undo.len() >= 3, "each upscale is one undo step");
    }

    #[test]
    fn curve_graph_adds_drags_and_removes_points() {
        let mut s = State::default();
        crate::scenes::add_photo(&mut s);
        s.tools.curve_ch = 1;
        use rune::Phase::*;
        s.curve_drag(Down, 0.5, 0.5, 1);
        s.curve_drag(Move, 0.5, 0.7, 1);
        s.curve_drag(Up, 0.5, 0.7, 1);
        let c = s.items[0].edits.adjust.curves[1];
        assert_eq!(c.len(), 3);
        assert!((c.eval(0.5) - 0.7).abs() < 1e-4);
        assert!(s.items[0].edits.adjust.curves[0].is_identity(), "only red");
        // Drag it out of the graph: gone on release.
        s.curve_drag(Down, 0.5, 0.7, 1);
        s.curve_drag(Move, 0.5, 1.3, 1);
        assert_eq!(s.shown_curve().len(), 2);
        s.curve_drag(Up, 0.5, 1.3, 1);
        assert!(s.items[0].edits.adjust.curves[1].is_identity());
        // Double press removes.
        s.curve_drag(Down, 0.3, 0.2, 1);
        s.curve_drag(Up, 0.3, 0.2, 1);
        assert_eq!(s.curve().len(), 3);
        s.curve_drag(Down, 0.3, 0.2, 2);
        assert_eq!(s.curve().len(), 2);
        // Endpoints move but never go away.
        s.curve_drag(Down, 0.0, 0.0, 1);
        s.curve_drag(Move, 0.1, -0.5, 1);
        s.curve_drag(Up, 0.1, -0.5, 1);
        assert_eq!(s.curve().len(), 2);
        assert_eq!(s.curve().points()[0], [0.1, 0.0]);
    }

    #[test]
    fn picking_sets_the_replace_colors() {
        let mut s = State::default();
        crate::scenes::add_photo(&mut s);
        s.toggle_pick(Pick::ReplaceFrom);
        s.pick_replace(0, 0.5, 0.2);
        let r = s.items[0].edits.color_replace.expect("replace on");
        assert_eq!(s.tools.pick, Pick::None);
        s.toggle_pick(Pick::ReplaceTo);
        s.pick_replace(0, 0.9, 0.9);
        let r2 = s.items[0].edits.color_replace.unwrap();
        assert_eq!(r2.from, r.from, "source kept");
        assert!(r2.to.is_some());
        // Re-picking samples the original, not the replaced result.
        s.toggle_pick(Pick::ReplaceFrom);
        s.pick_replace(0, 0.5, 0.2);
        assert_eq!(s.items[0].edits.color_replace.unwrap().from, r.from);
    }

    #[test]
    fn knockout_is_a_live_edit_with_a_picked_garment() {
        let mut s = State::default();
        let img = image::RgbaImage::from_fn(200, 100, |x, _| {
            let v = (x * 255 / 199) as u8;
            image::Rgba([v, v, v, 255])
        });
        s.items.push(Item::new("ramp.png", img, 50.8)); // 200 px over 2 in
        s.select(Some(0));
        s.set_knockout(Some(opendtf_rip::knockout::BLACK));
        let k = s.items[0].edits.knockout.expect("knockout on");
        assert!((k.px_per_inch - 100.0).abs() < 0.01, "sized for the item");
        s.items[0].process_now();
        assert_eq!(s.items[0].semi_px, 0, "solid or clear only");
        assert_eq!(
            s.items[0].image.get_pixel(0, 50).0[3],
            0,
            "black is knocked out"
        );
        assert_eq!(s.items[0].image.get_pixel(199, 50).0[3], 255, "white stays");
        // A slider drag is one undo step.
        let steps = s.undo.len();
        s.edit_knockout(false, |k| k.end = 0.5);
        s.edit_knockout(false, |k| k.end = 0.6);
        s.edit_knockout(true, |k| k.end = 0.7);
        assert_eq!(s.undo.len(), steps + 1);
        assert_eq!(s.items[0].edits.knockout.unwrap().end, 0.7);
        // Picking samples the artwork without the knockout.
        s.toggle_picker(crate::colorpick::ColorTarget::Knockout);
        s.toggle_picker_dropper();
        s.picker_sample(0, 0.995, 0.5);
        assert_eq!(s.tools.pick, Pick::None);
        assert!(s.items[0].edits.knockout.unwrap().garment[0] > 240);
        // The tool's Reset clears it with the halftone.
        s.tool = crate::Tool::Halftone;
        s.reset_tool();
        assert!(s.items[0].edits.knockout.is_none());
    }

    #[test]
    fn halftone_is_live_and_sized_from_the_edited_artwork() {
        let mut s = State::default();
        let img = image::RgbaImage::from_pixel(100, 100, image::Rgba([90, 90, 90, 255]));
        s.items.push(Item::new("low.png", img, 25.4)); // 100 dpi
        s.select(Some(0));
        s.set_halftone(true);
        let h = s.items[0].halftone.expect("halftone on");
        assert!((h.px_per_inch - 100.0).abs() < 0.01);
        s.items[0].process_now();
        // The halftone renders above the source size (small cells) …
        assert!(s.items[0].image.width() > 100);
        // … but the screen keeps sizing for the edited artwork.
        let steps = s.undo.len();
        s.halftone_live(false, |h| h.lpi = 40.0);
        s.halftone_live(true, |h| h.lpi = 45.0);
        assert_eq!(s.undo.len(), steps + 1, "one undo step per drag");
        let h = s.items[0].halftone.unwrap();
        assert_eq!(h.lpi, 45.0);
        assert!((h.px_per_inch - 100.0).abs() < 0.01, "{}", h.px_per_inch);
        assert_eq!(s.halftone_shown().lpi, 45.0);
        // Off and on again, undoable.
        s.set_halftone(false);
        assert!(s.items[0].halftone.is_none());
        assert!(s.undo());
        assert!(s.items[0].halftone.is_some());
    }

    #[test]
    fn garment_preview_is_saved_with_the_sheet() {
        let mut s = State::default();
        assert_eq!(s.print.garment, None, "film look by default");
        s.set_garment(Some(GARMENTS[3].1));
        let json = serde_json::to_string(&s.print).unwrap();
        let back: crate::Print = serde_json::from_str(&json).unwrap();
        assert_eq!(back.garment, Some(GARMENTS[3].1));
        // Older files without it load with the film look.
        let old: crate::Print = serde_json::from_str("{}").unwrap();
        assert_eq!(old.garment, None);
        assert_eq!(old.white_screen, None, "solid white unless turned on");
        // The halftoned white is saved with the sheet too.
        s.print.white_screen = Some(opendtf_rip::underbase::WhiteScreen::default());
        let json = serde_json::to_string(&s.print).unwrap();
        let back: crate::Print = serde_json::from_str(&json).unwrap();
        assert_eq!(back.white_screen, s.print.white_screen);
    }

    /// 360 and 720 steps record their target; an older project's "300"
    /// (a factor no step makes) keeps its factor and its output; the method
    /// is saved per design, Automatic by default, and decides by content.
    #[test]
    fn upscale_steps_method_and_old_projects() {
        use opendtf_rip::resample::{Kernel, Method};
        let mut s = State::default();
        let photo = image::RgbaImage::from_fn(900, 600, |x, y| {
            image::Rgba([
                (x % 251) as u8,
                (y * 3 % 253) as u8,
                ((x * y) % 249) as u8,
                255,
            ])
        });
        s.items.push(Item::new("photo.png", photo, 100.0));
        s.select(Some(0));
        assert_eq!(s.items[0].edits.method, Method::Automatic);
        assert_eq!(s.items[0].method(), Method::PreserveDetails);
        s.upscale_to_target(720);
        let u = s.items[0].edits.upscale.unwrap();
        assert_eq!(u.target_ppi, Some(720));
        assert!((u.factor - 720.0 / 228.6).abs() < 0.02, "{}", u.factor);
        // An old project's upscale to 300: no target, its factor as saved.
        let old: opendtf_rip::filters::Upscale =
            serde_json::from_str(r#"{"factor": 3.94, "sharpen": 40.0, "smooth": true}"#).unwrap();
        assert_eq!(
            (old.target_ppi, old.factor, old.reduce_noise),
            (None, 3.94, 0.0)
        );
        // Pixel art: Automatic picks Nearest neighbor for the print step.
        let art = image::RgbaImage::from_fn(32, 32, |x, y| {
            if (x / 4 + y / 4) % 2 == 0 {
                image::Rgba([220, 30, 40, 255])
            } else {
                image::Rgba([20, 20, 20, 255])
            }
        });
        s.items.push(Item::new("badge.png", art, 20.0));
        s.select(Some(1));
        assert_eq!(s.items[1].method(), Method::Nearest);
        assert_eq!(s.settings_for(&s.items[1]).resample, Kernel::Nearest);
        // A chosen method is saved with the design and used to print.
        s.set_method(Method::Smooth);
        assert_eq!(s.items[1].edits.method, Method::Smooth);
        assert_eq!(s.settings_for(&s.items[1]).resample, Kernel::CatmullRom);
        assert_eq!(
            s.settings_for(&s.items[0]).resample,
            Kernel::Triangle,
            "photos as before"
        );
    }

    /// Layout › Upscale shows the six steps, the ppi line and Method; Reduce
    /// noise appears for Preserve details with an upscale.
    #[test]
    fn the_layout_panel_shows_upscale_method_and_reduce_noise() {
        let mut s = State::default();
        let photo = image::RgbaImage::from_fn(600, 400, |x, y| {
            image::Rgba([
                (x % 251) as u8,
                (y * 3 % 253) as u8,
                ((x * y) % 249) as u8,
                255,
            ])
        });
        s.items.push(Item::new("photo.png", photo, 100.0));
        s.select(Some(0));
        s.collapsed = [false; 6];
        s.upscale_to_target(360);
        s.items[0].process_now();
        let mut rt = rune::Runtime::new(
            s,
            crate::view::view,
            (1400.0, 900.0),
            rune::Env::new(true, 1.0),
        );
        rt.frame(1.0 / 60.0);
        let keys: Vec<String> = rt
            .elements()
            .into_iter()
            .filter_map(|e| e.key.clone())
            .collect();
        for k in ["upscale-dpi", "method-layout-trigger", "up-noise"] {
            assert!(keys.iter().any(|x| x.starts_with(k)), "{k}: {keys:?}");
        }
        let line = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("upscale-dpi"))
            .and_then(|e| e.text.clone())
            .unwrap_or_default();
        assert!(
            line.contains("ppi → 360 ppi") && line.contains("even on the print grid"),
            "{line}"
        );
    }

    /// Color › Pure colors: off by default, per sheet (saved with it), into
    /// every design's print settings; the row and its line follow.
    #[test]
    fn pure_colors_is_a_sheet_setting_off_by_default() {
        let mut s = State::default();
        s.items.push(Item::new(
            "strip.png",
            image::RgbaImage::from_pixel(40, 20, image::Rgba([0, 255, 255, 255])),
            30.0,
        ));
        assert!(!s.print.pure_colors);
        assert!(!s.settings_for(&s.items[0]).pure_colors);
        s.set_pure_colors(true);
        assert!(s.settings_for(&s.items[0]).pure_colors);
        let f = s.project_file(None, crate::project::Embed::Never).unwrap();
        assert!(f.sheet.print.pure_colors, "saved with the sheet");
        let old: crate::Print = serde_json::from_str("{}").unwrap();
        assert!(!old.pure_colors, "older files: off");
        s.collapsed = [false; 6];
        let mut rt = rune::Runtime::new(
            s,
            crate::view::view,
            (1400.0, 900.0),
            rune::Env::new(true, 1.0),
        );
        rt.frame(1.0 / 60.0);
        let line = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("pure-colors-line"))
            .and_then(|e| e.text.clone())
            .unwrap_or_default();
        assert_eq!(line, "Pure C, M, Y, K, R, G, B print as solid ink");
    }
}
