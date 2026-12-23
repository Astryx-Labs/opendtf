//! Before / Split / After while an editing tool is open (the tool bar's
//! Compare control and `\`). Before is the selected design with every edit
//! except the open tool's own: Adjust colors without its adjustments,
//! Halftone without the halftone and knockout, Remove background and Magic
//! wand with the background back. It is made on the display proxy, off the
//! UI thread, and cached per design and edit stack.
//!
//! Compare is a view only: it never changes an item, so it never reaches
//! the print, the queue or a saved project.

use std::sync::Arc;

use opendtf_rip::art_halftone::ArtHalftone;
use opendtf_rip::histogram::Histogram;
use rune::Pixels;

use crate::edit::{self, Edits};
use crate::{LiveDone, LiveJob, State, Tool, live_process};

/// What the canvas shows of the selected design while an editing tool is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Compare {
    /// The design with the edits (the normal view).
    #[default]
    After,
    /// Without the open tool's edits.
    Before,
    /// Before on the left of a divider, After on the right.
    Split,
}

impl Compare {
    pub const ALL: [Compare; 3] = [Compare::Before, Compare::Split, Compare::After];

    pub fn name(self) -> &'static str {
        match self {
            Compare::After => "After",
            Compare::Before => "Before",
            Compare::Split => "Split",
        }
    }
}

/// Tools with Before / Split / After (Crop and Text change the design's
/// shape or are the design itself: nothing to hold side by side).
pub fn compares(t: Tool) -> bool {
    matches!(
        t,
        Tool::Adjust | Tool::Halftone | Tool::RemoveBg | Tool::Wand
    )
}

/// `e` and `h` without `tool`'s own edits (what its Reset clears).
pub fn without_tool(
    tool: Tool,
    mut e: Edits,
    mut h: Option<ArtHalftone>,
) -> (Edits, Option<ArtHalftone>) {
    match tool {
        Tool::Adjust => {
            e.adjust = edit::Adjust::default();
            e.denoise = None;
            e.color_replace = None;
        }
        Tool::RemoveBg | Tool::Wand => {
            e.remove_bg = None;
            e.choke_px = 0;
            e.feather_px = 0.0;
            e.solid_edges = None;
        }
        Tool::Halftone => {
            h = None;
            e.knockout = None;
        }
        Tool::Crop => e.crop = None,
        _ => {}
    }
    (e, h)
}

/// How many of the Adjust colors settings differ from their defaults
/// (each slider, each channel's levels and curve, denoise, replace color).
pub fn adjust_changes(e: &Edits) -> usize {
    let a = &e.adjust;
    let d = edit::Adjust::default();
    let sliders = [
        (a.exposure, d.exposure),
        (a.brightness, d.brightness),
        (a.contrast, d.contrast),
        (a.saturation, d.saturation),
        (a.vibrance, d.vibrance),
        (a.hue, d.hue),
        (a.gamma, d.gamma),
        (a.temperature, d.temperature),
        (a.tint, d.tint),
        (a.sharpen, d.sharpen),
        (a.radius, d.radius),
    ];
    let mut n = sliders.iter().filter(|(v, d)| v != d).count();
    n += (a.black != d.black || a.white != d.white) as usize;
    n += a
        .levels
        .iter()
        .zip(&d.levels)
        .filter(|(v, d)| v != d)
        .count();
    n += a
        .curves
        .iter()
        .zip(&d.curves)
        .filter(|(v, d)| v != d)
        .count();
    n + e.denoise.is_some() as usize + e.color_replace.is_some() as usize
}

fn count(n: usize) -> Option<String> {
    match n {
        0 => None,
        1 => Some("1 change".into()),
        n => Some(format!("{n} changes")),
    }
}

/// The Before image of one design: the proxy with the other tools' edits.
pub struct BeforeImg {
    source: Arc<image::RgbaImage>,
    edits: Edits,
    halftone: Option<ArtHalftone>,
    pub px: Pixels,
    pub hist: Arc<Histogram>,
}

/// The Compare state and its background job.
pub struct CompareState {
    pub mode: Compare,
    /// Split: the divider across the design, 0 (left edge) … 1 (right).
    pub split: f32,
    cache: Option<BeforeImg>,
    job: rune::Latest<LiveDone>,
    inflight: bool,
}

impl Default for CompareState {
    fn default() -> Self {
        Self {
            mode: Compare::After,
            split: 0.5,
            cache: None,
            job: rune::Latest::default(),
            inflight: false,
        }
    }
}

impl CompareState {
    pub fn set_waker(&mut self, w: rune::Waker) {
        self.job.set_waker(w);
    }
}

impl State {
    /// The tool bar's change count for the open tool: "2 changes",
    /// "Knockout on"; None when the tool changed nothing on the design.
    pub fn tool_changes(&self) -> Option<String> {
        let it = self.item()?;
        let e = &it.edits;
        match self.tool {
            Tool::Adjust => count(adjust_changes(e)),
            Tool::RemoveBg | Tool::Wand => {
                let edges = (e.choke_px > 0) as usize
                    + (e.feather_px > 0.0) as usize
                    + e.solid_edges.is_some() as usize;
                match e.remove_bg.map_or(0, |r| r.len()) {
                    // Several cleared areas: "3 areas", then the edges.
                    n @ 2.. => Some(match edges {
                        0 => format!("{n} areas"),
                        1 => format!("{n} areas · 1 edge change"),
                        k => format!("{n} areas · {k} edge changes"),
                    }),
                    n => count(n + edges),
                }
            }
            Tool::Halftone => match (it.halftone.is_some(), e.knockout.is_some()) {
                (true, true) => Some("Halftone and knockout".into()),
                (true, false) => Some("Halftone on".into()),
                (false, true) => Some("Knockout on".into()),
                (false, false) => None,
            },
            Tool::Crop => e.crop.is_some().then(|| "Cropped".into()),
            _ => None,
        }
    }

    /// The open tool has Before / Split / After and a design to show it on.
    pub fn can_compare(&self) -> bool {
        compares(self.tool) && self.item().is_some()
    }

    /// The edit stack Before shows for the primary design (None when the
    /// compare is off or there's nothing to compare).
    fn before_key(&self) -> Option<(usize, Edits, Option<ArtHalftone>)> {
        if self.compare.mode == Compare::After || !self.can_compare() {
            return None;
        }
        let i = self.primary()?;
        let it = &self.items[i];
        let (e, h) = without_tool(self.tool, it.edits, it.halftone);
        Some((i, e, h))
    }

    /// Before's pixels for design `i`, if the canvas shows them now: the
    /// untouched proxy, the design itself when the tool changed nothing, or
    /// the cached result (None while it's being made: After shows meanwhile).
    pub fn before_pixels(&self, i: usize) -> Option<&Pixels> {
        let (k, e, h) = self.before_key()?;
        if k != i {
            return None;
        }
        let it = &self.items[i];
        if (e, h) == (it.edits, it.halftone) {
            return Some(&it.art);
        }
        if e.is_identity() && h.is_none() {
            return Some(&it.before);
        }
        self.compare
            .cache
            .as_ref()
            .filter(|c| Arc::ptr_eq(&c.source, &it.source) && (c.edits, c.halftone) == (e, h))
            .map(|c| &c.px)
    }

    /// The histogram of what Before shows (None: not showing Before).
    pub fn before_hist(&self, i: usize) -> Option<Arc<Histogram>> {
        if self.compare.mode != Compare::Before {
            return None;
        }
        let (k, e, h) = self.before_key()?;
        if k != i {
            return None;
        }
        let it = &self.items[i];
        if (e, h) == (it.edits, it.halftone) {
            return Some(it.hist.clone());
        }
        if e.is_identity() && h.is_none() {
            return Some(it.src_hist.clone());
        }
        self.compare
            .cache
            .as_ref()
            .filter(|c| Arc::ptr_eq(&c.source, &it.source) && (c.edits, c.halftone) == (e, h))
            .map(|c| c.hist.clone())
    }

    /// Make Before for the selected design if the canvas needs it and it
    /// isn't cached (off the UI thread; at once in tests and headless scenes).
    pub fn pump_before(&mut self) {
        let Some((i, e, h)) = self.before_key() else {
            return;
        };
        let it = &self.items[i];
        if (e, h) == (it.edits, it.halftone) || (e.is_identity() && h.is_none()) {
            return;
        }
        if self
            .compare
            .cache
            .as_ref()
            .is_some_and(|c| Arc::ptr_eq(&c.source, &it.source) && (c.edits, c.halftone) == (e, h))
        {
            return;
        }
        let job = LiveJob {
            index: i,
            source: it.source.clone(),
            proxy: it.proxy.clone(),
            scale: it.proxy_scale(),
            edits: e,
            halftone: h,
            seq: 0,
        };
        if crate::headless() || cfg!(test) {
            let r = live_process(job);
            self.before_done(r);
            return;
        }
        if self.compare.inflight {
            return;
        }
        self.compare.inflight = true;
        self.compare.job.request(job, live_process);
    }

    fn before_done(&mut self, r: LiveDone) {
        self.compare.cache = Some(BeforeImg {
            px: Pixels::from_rgba(r.art.width(), r.art.height(), r.art.into_raw()),
            hist: r.hist,
            source: r.source,
            edits: r.edits,
            halftone: r.halftone,
        });
    }

    /// Pick up a finished Before and start the next one if the selection or
    /// the other edits moved on meanwhile. True when something changed.
    pub fn poll_compare(&mut self) -> bool {
        let mut changed = false;
        if let Some(r) = self.compare.job.take() {
            self.compare.inflight = false;
            self.before_done(r);
            changed = true;
        }
        self.pump_before();
        changed
    }

    /// The Compare control: Before, Split or After.
    pub fn set_compare(&mut self, m: Compare) {
        if m != Compare::After && !self.can_compare() {
            return;
        }
        self.compare.mode = m;
        self.pump_before();
    }

    /// `\`: Before ↔ After (from Split, Before). False when the open tool
    /// has no compare.
    pub fn flip_compare(&mut self) -> bool {
        if !self.can_compare() {
            return false;
        }
        self.set_compare(match self.compare.mode {
            Compare::Before => Compare::After,
            Compare::After | Compare::Split => Compare::Before,
        });
        true
    }

    /// Back to After (a new tool or another design).
    pub fn reset_compare(&mut self) {
        self.compare.mode = Compare::After;
        self.compare.split = 0.5;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenes;

    fn photo() -> State {
        let mut s = State::default();
        scenes::add_photo(&mut s);
        s
    }

    #[test]
    fn change_counts_follow_each_tools_edits() {
        let mut s = photo();
        s.set_tool(Tool::Adjust);
        assert_eq!(s.tool_changes(), None);
        s.edit(|e| e.adjust.exposure = 1.0);
        assert_eq!(s.tool_changes().as_deref(), Some("1 change"));
        s.edit(|e| {
            e.adjust.contrast = 20.0;
            e.adjust.curves[0] = edit::Curve::from_points(&[[0.0, 0.1], [1.0, 1.0]]);
        });
        assert_eq!(s.tool_changes().as_deref(), Some("3 changes"));
        // Other tools' edits don't count here.
        s.edit(|e| e.solid_edges = Some(128));
        assert_eq!(s.tool_changes().as_deref(), Some("3 changes"));
        s.set_tool(Tool::RemoveBg);
        assert_eq!(s.tool_changes().as_deref(), Some("1 change"));
        s.set_tool(Tool::Wand);
        assert_eq!(s.tool_changes().as_deref(), Some("1 change"));
        s.set_tool(Tool::Halftone);
        assert_eq!(s.tool_changes(), None);
        s.edit(|e| e.knockout = Some(opendtf_rip::knockout::Knockout::default()));
        assert_eq!(s.tool_changes().as_deref(), Some("Knockout on"));
        s.set_tool(Tool::Crop);
        assert_eq!(s.tool_changes(), None);
        s.set_tool(Tool::Text);
        assert_eq!(s.tool_changes(), None);
    }

    #[test]
    fn reset_clears_only_the_open_tools_edits_in_one_undo_step() {
        let mut s = photo();
        let ht = Some(crate::Halftone::default().options(300.0));
        s.edit(|e| {
            e.adjust.exposure = 1.0;
            e.denoise = Some(Default::default());
            e.solid_edges = Some(128);
            e.choke_px = 2;
            e.knockout = Some(opendtf_rip::knockout::Knockout::default());
            e.flip_h = true;
        });
        s.items[0].halftone = ht;
        let full = (s.items[0].edits, s.items[0].halftone);
        // Adjust colors: the adjustments go; the halftone, knockout, edges
        // and flip stay. One undo step brings them back.
        s.set_tool(Tool::Adjust);
        let steps = s.undo.len();
        s.reset_tool();
        assert_eq!(s.undo.len(), steps + 1, "one undo step");
        let e = s.items[0].edits;
        assert!(e.adjust.is_identity() && e.denoise.is_none());
        assert_eq!((e.solid_edges, e.choke_px, e.flip_h), (Some(128), 2, true));
        assert_eq!((e.knockout, s.items[0].halftone), (full.0.knockout, ht));
        assert!(!s.can_reset_tool());
        assert_eq!(s.tool_changes(), None);
        assert!(s.undo());
        assert_eq!((s.items[0].edits, s.items[0].halftone), full);
        // Halftone: the halftone and knockout go, the rest stays.
        s.set_tool(Tool::Halftone);
        s.reset_tool();
        let e = s.items[0].edits;
        assert_eq!((e.knockout, s.items[0].halftone), (None, None));
        assert_eq!((e.adjust.exposure, e.solid_edges), (1.0, Some(128)));
        assert!(s.undo());
        // Remove background / Magic wand: the background comes back only.
        for t in [Tool::RemoveBg, Tool::Wand] {
            s.set_tool(t);
            assert!(s.can_reset_tool());
            s.reset_tool();
            let e = s.items[0].edits;
            assert_eq!((e.solid_edges, e.choke_px), (None, 0));
            assert_eq!(
                (e.adjust.exposure, e.knockout, s.items[0].halftone),
                (1.0, full.0.knockout, ht)
            );
            assert!(s.undo());
            assert_eq!((s.items[0].edits, s.items[0].halftone), full);
        }
    }

    #[test]
    fn clear_crop_clears_the_box_first_then_the_applied_crop_in_one_step() {
        let mut s = photo();
        s.set_tool(Tool::Crop);
        assert!(!s.can_reset_tool());
        s.crop = [0.1, 0.1, 0.5, 0.5];
        s.apply_crop();
        assert!(s.items[0].edits.crop.is_some());
        // A new box on the cropped design: Clear crop drops the box only,
        // no undo step.
        s.crop = [0.2, 0.2, 0.4, 0.4];
        let steps = s.undo.len();
        s.reset_tool();
        assert_eq!(s.crop, crate::FULL);
        assert!(s.items[0].edits.crop.is_some(), "the applied crop stays");
        assert_eq!(s.undo.len(), steps);
        assert_eq!(s.tool_changes().as_deref(), Some("Cropped"));
        // Then the applied crop: one undo step.
        assert!(s.can_reset_tool());
        s.reset_tool();
        assert!(s.items[0].edits.crop.is_none());
        assert_eq!(s.undo.len(), steps + 1);
        assert!(!s.can_reset_tool());
        assert!(s.undo());
        assert!(s.items[0].edits.crop.is_some());
    }

    #[test]
    fn before_leaves_out_only_the_open_tools_edits() {
        let e = Edits {
            adjust: edit::Adjust {
                exposure: 1.0,
                ..Default::default()
            },
            solid_edges: Some(128),
            knockout: Some(opendtf_rip::knockout::Knockout::default()),
            flip_h: true,
            ..Default::default()
        };
        let h = Some(crate::Halftone::default().options(300.0));
        let (a, ah) = without_tool(Tool::Adjust, e, h);
        assert!(a.adjust.is_identity());
        assert_eq!(
            (a.solid_edges, a.knockout, a.flip_h),
            (e.solid_edges, e.knockout, true)
        );
        assert_eq!(ah, h);
        let (b, bh) = without_tool(Tool::Halftone, e, h);
        assert_eq!((b.knockout, bh), (None, None));
        assert_eq!((b.adjust, b.solid_edges), (e.adjust, e.solid_edges));
        let (r, rh) = without_tool(Tool::RemoveBg, e, h);
        assert_eq!(r.solid_edges, None);
        assert_eq!((r.adjust, r.knockout, rh), (e.adjust, e.knockout, h));
        assert_eq!(without_tool(Tool::Wand, e, h), (r, rh));
    }

    #[test]
    fn before_shows_the_design_without_this_tools_edits() {
        let mut s = photo();
        s.edit(|e| e.flip_horizontal());
        s.set_tool(Tool::Adjust);
        s.edit(|e| e.adjust.exposure = 2.0);
        scenes::render_all_now(&mut s);
        assert!(s.before_pixels(0).is_none(), "After: no Before");
        s.set_compare(Compare::Before);
        let px = s.before_pixels(0).expect("made at once in tests");
        // The flip stays; the exposure doesn't.
        let want = edit::apply_scaled(
            &s.items[0].proxy,
            &Edits {
                flip_h: true,
                ..Default::default()
            },
            s.items[0].proxy_scale(),
        );
        assert_eq!(
            px.to_rgba(),
            Some((want.width(), want.height(), want.into_raw())),
            "the proxy with only the flip"
        );
        let hist = s.before_hist(0).expect("Before's histogram");
        assert!(hist.mean_luma() < s.items[0].hist.mean_luma() - 10.0);
        // A tool with nothing to compare (no edits of its own) shows the design.
        s.set_tool(Tool::RemoveBg);
        s.set_compare(Compare::Before);
        assert!(std::ptr::eq(s.before_pixels(0).unwrap(), &s.items[0].art));
    }

    #[test]
    fn backslash_flips_and_compare_resets_on_tool_or_selection_change() {
        let mut s = photo();
        s.set_tool(Tool::Crop);
        assert!(!s.flip_compare(), "Crop has no compare");
        assert_eq!(s.compare.mode, Compare::After);
        s.set_tool(Tool::Adjust);
        assert!(s.flip_compare());
        assert_eq!(s.compare.mode, Compare::Before);
        assert!(s.flip_compare());
        assert_eq!(s.compare.mode, Compare::After);
        s.set_compare(Compare::Split);
        s.compare.split = 0.3;
        assert!(s.flip_compare());
        assert_eq!(s.compare.mode, Compare::Before, "from Split to Before");
        // Leaving the tool goes back to After.
        s.set_tool(Tool::Halftone);
        assert_eq!(s.compare.mode, Compare::After);
        s.set_compare(Compare::Split);
        s.set_tool(Tool::Halftone);
        assert_eq!(s.compare.mode, Compare::After);
        assert_eq!(s.compare.split, 0.5);
        // Another design: After.
        scenes::add_photo(&mut s);
        s.select(Some(0));
        s.set_compare(Compare::Before);
        s.select(Some(1));
        assert_eq!(s.compare.mode, Compare::After);
        // The key itself.
        let ev = rune::KeyEvent {
            key: rune::Key::Text("\\".into()),
            mods: rune::Mods::default(),
        };
        assert_eq!(
            crate::keys::action(&ev),
            Some(crate::keys::Action::FlipCompare)
        );
    }

    #[test]
    fn compare_never_reaches_the_print_or_the_project() {
        let mut s = photo();
        s.set_tool(Tool::Adjust);
        s.edit(|e| e.adjust.saturation = 50.0);
        scenes::render_all_now(&mut s);
        let print = s.sheet_items();
        let project = |s: &State| {
            serde_json::to_string(&s.project_file(None, crate::project::Embed::Needed).unwrap())
                .unwrap()
        };
        let (file, print_fp) = (project(&s), s.fingerprint());
        for m in [Compare::Before, Compare::Split] {
            s.set_compare(m);
            assert!(s.before_pixels(0).is_some());
            let now = s.sheet_items();
            assert_eq!(now.len(), print.len());
            for (a, b) in now.iter().zip(&print) {
                assert!(
                    Arc::ptr_eq(&a.image, &b.image),
                    "the print uses the edited image"
                );
            }
            assert_eq!(project(&s), file, "nothing of compare is saved");
            assert_eq!(s.fingerprint(), print_fp, "compare is no unsaved change");
            assert_eq!(s.items[0].edits.adjust.saturation, 50.0);
        }
    }
}
