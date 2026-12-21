//! The Knockout panel's flow (Halftone tool): pick a design, say what color
//! the shirt is, then tune how much of the design drops out.
//!
//! Steps: **Design** (nothing selected: click a design on the sheet) →
//! **Shirt** (Black, White or Color…; Color picks the shirt color on the
//! sheet with the eyedropper) → **Tune** (presets, the ramp with the two
//! thresholds, the fade pattern). An item that already has a knockout opens
//! on Tune. The shirt chosen in the Shirt step is only a draft until
//! "Next: Tune" turns the knockout on (one undo step), so backing out
//! changes nothing.
//!
//! The two thresholds are the knockout's `start` and `end`
//! ([`opendtf_rip::knockout::Knockout`]): a pixel whose difference to the
//! shirt is at or below `start` is removed completely (the shirt shows),
//! at or above `end` it prints solid, and in between it fades through the
//! halftone screen.
//!
//! Also here: the ramp under the thresholds (the design's own colors from
//! the shirt color to the farthest one) and the pink "Highlight on the
//! sheet" overlay of what drops out. Both are made from a small copy of the
//! artwork with every edit but the knockout, cached per item, and are
//! view-only: nothing here reaches the print.

use std::sync::Arc;

use image::RgbaImage;
use opendtf_rip::knockout::{self, Knockout, Screen};
use rune::{Pixels, TextEdit};

use crate::colorpick::{parse_hex, push_front, to_hex};
use crate::tools::Pick;
use crate::{Item, State, edit};

/// What the shirt is, as the Shirt step's tiles say it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Choice {
    #[default]
    Black,
    White,
    Color,
}

impl Choice {
    /// The tile for an existing garment color.
    pub fn of(g: [u8; 3]) -> Choice {
        match g {
            knockout::BLACK => Choice::Black,
            knockout::WHITE => Choice::White,
            _ => Choice::Color,
        }
    }
}

/// The step the panel shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// No design selected.
    Design,
    /// What color is the shirt? (Black / White / Color…)
    Shirt,
    /// Color…: pick the shirt color on the sheet.
    Color,
    /// The knockout is on: presets, ramp, fade pattern.
    Tune,
}

/// How much drops out: preset thresholds (start, end).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preset {
    Subtle,
    Balanced,
    Strong,
}

impl Preset {
    pub const ALL: [Preset; 3] = [Preset::Subtle, Preset::Balanced, Preset::Strong];

    pub fn name(self) -> &'static str {
        match self {
            Preset::Subtle => "Subtle",
            Preset::Balanced => "Balanced",
            Preset::Strong => "Strong",
        }
    }

    pub fn help(self) -> &'static str {
        match self {
            Preset::Subtle => "Drops only colors very close to the shirt",
            Preset::Balanced => "The usual starting point",
            Preset::Strong => "Lets more of the shirt through: softer, vintage look",
        }
    }

    /// (start, end): removed at or below `start`, solid from `end`.
    /// Balanced is the knockout's default. Subtle removes only near-exact
    /// shirt colors and turns solid early (few dots); Strong removes a wide
    /// band around the shirt color and fades over a long range.
    pub fn values(self) -> (f32, f32) {
        match self {
            Preset::Subtle => (0.05, 0.25),
            Preset::Balanced => (knockout::DEFAULT_START, knockout::DEFAULT_END),
            Preset::Strong => (0.20, 0.60),
        }
    }

    /// The preset a knockout's thresholds match, if any (a manual change
    /// matches none).
    pub fn of(k: &Knockout) -> Option<Preset> {
        Preset::ALL.into_iter().find(|p| {
            let (s, e) = p.values();
            (k.start - s).abs() < 0.0005 && (k.end - e).abs() < 0.0005
        })
    }
}

/// The Shirt / Color steps' draft, for one item.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Setup {
    /// The item it's for ([`item_key`]).
    pub item: usize,
    pub step: Step,
    pub choice: Choice,
}

/// Recent shirt colors kept (newest first).
pub const RECENT_SHIRTS: usize = 6;

/// The highlight's pink (view only, never printed).
pub const HIGHLIGHT: [u8; 3] = [0xe0, 0x55, 0x9b];
/// Its opacity where a pixel drops out completely.
const HIGHLIGHT_ALPHA: f32 = 0.5;

/// Longest side of the small working copy the ramp and highlight use.
const WORK_PX: u32 = 480;
/// Ramp resolution (difference steps from 0 to 100 %).
pub const RAMP_BINS: usize = 50;
/// Pixels sampled for the ramp at most.
const RAMP_SAMPLES: usize = 40_000;

/// Panel state of the knockout flow (not part of the edit stack).
#[derive(Default)]
pub struct KoUi {
    /// The Shirt / Color draft (None: the step follows the item).
    pub setup: Option<Setup>,
    /// The shirt color picked in the Color step (not applied yet).
    pub color: Option<[u8; 3]>,
    /// The Color step's hex field, and whether it's being typed in.
    pub hex: TextEdit,
    pub hex_focused: bool,
    /// "Highlight on the sheet" (off: no overlay). On by default.
    pub no_highlight: bool,
    /// The ramp handle being dragged: 0 = start, 1 = end.
    pub grab: Option<u8>,
    /// The handle last pressed (a double-click on the ramp resets it).
    pub last_grab: Option<u8>,
    /// Small artwork, ramp and highlight for the selected item.
    pub cache: std::cell::RefCell<Cache>,
}

/// What the ramp and the highlight are made from, cached.
#[derive(Default)]
pub struct Cache {
    work: Option<(WorkKey, Arc<RgbaImage>)>,
    ramp: Option<((WorkKey, [u8; 3]), Ramp)>,
    mask: Option<((WorkKey, Knockout), Pixels)>,
}

/// The ramp's colors, shared with the view.
type Ramp = Arc<Vec<[u8; 3]>>;

/// An item's identity (its artwork) and the edits the working copy has.
type WorkKey = (usize, opendtf_rip::edit::Edits);

/// A stable identity for an item: its artwork (indices move when items
/// are removed; copies share it, which is fine for a draft).
pub fn item_key(it: &Item) -> usize {
    Arc::as_ptr(&it.source) as usize
}

/// The edits without the knockout itself.
fn base_edits(it: &Item) -> opendtf_rip::edit::Edits {
    opendtf_rip::edit::Edits {
        knockout: None,
        ..it.edits
    }
}

/// A small copy of the artwork with every edit except the knockout.
fn work_image(it: &Item) -> RgbaImage {
    let p = &it.proxy;
    let long = p.width().max(p.height()).max(1);
    let (img, k) = if long > WORK_PX {
        let f = WORK_PX as f32 / long as f32;
        let (w, h) = (
            ((p.width() as f32 * f).round() as u32).max(1),
            ((p.height() as f32 * f).round() as u32).max(1),
        );
        (
            image::imageops::resize(p.as_ref(), w, h, image::imageops::FilterType::Triangle),
            it.proxy_scale() * w as f32 / p.width().max(1) as f32,
        )
    } else {
        (p.as_ref().clone(), it.proxy_scale())
    };
    edit::apply_scaled(&img, &base_edits(it), k)
}

/// The ramp: `RAMP_BINS` colors from the shirt color (difference 0) to the
/// design's farthest color, each the average of the design's colors at that
/// difference from the shirt (gaps interpolated, held past the farthest).
pub fn ramp(img: &RgbaImage, garment: [u8; 3]) -> Vec<[u8; 3]> {
    let k = Knockout {
        garment,
        ..Default::default()
    };
    let mut sum = [[0f32; 3]; RAMP_BINS];
    let mut n = [0f32; RAMP_BINS];
    let px = img.as_raw().len() / 4;
    let stride = (px / RAMP_SAMPLES).max(1);
    for p in img.pixels().step_by(stride) {
        // Mostly transparent pixels are not the design's colors.
        if p.0[3] < 128 {
            continue;
        }
        let d = k.difference(p).clamp(0.0, 1.0);
        let b = ((d * RAMP_BINS as f32) as usize).min(RAMP_BINS - 1);
        // Colorful pixels count more, so a bin of mixed colors reads as
        // the design's hue rather than a muddy average.
        let [r, g, bl, _] = p.0;
        let sat = (r.max(g).max(bl) - r.min(g).min(bl)) as f32 / 255.0;
        let wt = 1.0 + 6.0 * sat;
        for (acc, v) in sum[b].iter_mut().zip(p.0) {
            *acc += v as f32 * wt;
        }
        n[b] += wt;
    }
    let avg = |b: usize| -> Option<[f32; 3]> { (n[b] > 0.0).then(|| sum[b].map(|v| v / n[b])) };
    // Known stops: the shirt at 0, then every filled bin.
    let mut stops: Vec<(f32, [f32; 3])> = vec![(0.0, garment.map(|v| v as f32))];
    for b in 0..RAMP_BINS {
        if let Some(c) = avg(b) {
            stops.push((b as f32 + 0.5, c));
        }
    }
    (0..RAMP_BINS)
        .map(|b| {
            let x = b as f32 + 0.5;
            let i = stops.iter().rposition(|(sx, _)| *sx <= x).unwrap_or(0);
            let (x0, c0) = stops[i];
            let c = match stops.get(i + 1) {
                Some(&(x1, c1)) if x1 > x0 => {
                    let t = (x - x0) / (x1 - x0);
                    [0, 1, 2].map(|j| c0[j] + (c1[j] - c0[j]) * t)
                }
                // Past the farthest color: hold it.
                _ => c0,
            };
            c.map(|v| v.round().clamp(0.0, 255.0) as u8)
        })
        .collect()
}

/// The highlight: pink where the knockout drops the design, as strong as
/// how much drops (fully removed areas strongest, the fade lighter).
pub fn highlight_mask(img: &RgbaImage, k: &Knockout) -> RgbaImage {
    let [r, g, b] = HIGHLIGHT;
    RgbaImage::from_fn(img.width(), img.height(), |x, y| {
        let p = img.get_pixel(x, y);
        // Clear areas of the design itself aren't printed anyway.
        if p.0[3] < 8 {
            return image::Rgba([0, 0, 0, 0]);
        }
        let drop = 1.0 - k.keep(p);
        let a = (drop * HIGHLIGHT_ALPHA * p.0[3] as f32).round() as u8;
        image::Rgba([r, g, b, a])
    })
}

impl State {
    /// The step the Knockout panel shows for the selection.
    pub fn ko_step(&self) -> Step {
        let Some(it) = self.item() else {
            return Step::Design;
        };
        match self.ko.setup {
            Some(su) if su.item == item_key(it) => su.step,
            _ if it.edits.knockout.is_some() => Step::Tune,
            _ => Step::Shirt,
        }
    }

    /// The tile the Shirt / Color step has selected.
    pub fn ko_choice(&self) -> Choice {
        let Some(it) = self.item() else {
            return Choice::Black;
        };
        match self.ko.setup {
            Some(su) if su.item == item_key(it) => su.choice,
            _ => it
                .edits
                .knockout
                .map_or(Choice::Black, |k| Choice::of(k.garment)),
        }
    }

    /// The draft is on (Shirt or Color step) for the selected item.
    pub fn ko_drafting(&self) -> bool {
        matches!(self.ko_step(), Step::Shirt | Step::Color)
    }

    fn ko_set_setup(&mut self, step: Step, choice: Choice) {
        let Some(key) = self.item().map(item_key) else {
            return;
        };
        self.ko.setup = Some(Setup {
            item: key,
            step,
            choice,
        });
    }

    /// A Shirt-step tile (or the Color step's compact row). Color… goes to
    /// the Color step with the eyedropper armed.
    pub fn ko_choose(&mut self, c: Choice) {
        if self.item().is_none() {
            return;
        }
        match c {
            Choice::Color => {
                if self.ko.color.is_none() {
                    self.ko.color = self.ko_color_start();
                }
                self.ko_sync_hex();
                self.ko_set_setup(Step::Color, Choice::Color);
                self.tools.pick = Pick::Garment;
            }
            _ => {
                self.ko_set_setup(Step::Shirt, c);
                if self.tools.pick == Pick::Garment {
                    self.tools.pick = Pick::None;
                }
            }
        }
    }

    /// The color the Color step starts from: the knockout's own color, the
    /// preview garment, or the last shirt color used.
    fn ko_color_start(&self) -> Option<[u8; 3]> {
        let not_bw = |g: &[u8; 3]| Choice::of(*g) == Choice::Color;
        self.item()
            .and_then(|it| it.edits.knockout)
            .map(|k| k.garment)
            .filter(not_bw)
            .or(self.print.garment.filter(not_bw))
            .or(self.prefs.prefs.recent_shirts.first().copied())
    }

    /// The garment the draft would apply.
    pub fn ko_draft_garment(&self) -> Option<[u8; 3]> {
        match self.ko_choice() {
            Choice::Black => Some(knockout::BLACK),
            Choice::White => Some(knockout::WHITE),
            Choice::Color => self.ko.color,
        }
    }

    /// Next: Tune. Turns the knockout on with the chosen shirt (one undo
    /// step; an existing knockout keeps its other settings).
    pub fn ko_next(&mut self) {
        let Some(g) = self.ko_draft_garment() else {
            return;
        };
        if self.tools.pick == Pick::Garment {
            self.tools.pick = Pick::None;
        }
        let same = self
            .item()
            .and_then(|it| it.edits.knockout)
            .is_some_and(|k| k.garment == g);
        if !same {
            self.set_knockout(Some(g));
        }
        if Choice::of(g) == Choice::Color {
            self.ko_remember(g);
        }
        self.ko.setup = None;
    }

    /// Back: Color → Shirt; Shirt → Tune when there's a knockout already,
    /// else back to choosing a design.
    pub fn ko_back(&mut self) {
        if self.tools.pick == Pick::Garment {
            self.tools.pick = Pick::None;
        }
        match self.ko_step() {
            Step::Color => self.ko_set_setup(Step::Shirt, Choice::Color),
            Step::Shirt => {
                self.ko.setup = None;
                if self.item().is_some_and(|it| it.edits.knockout.is_none()) {
                    self.select(None);
                }
            }
            _ => {}
        }
    }

    /// The design chip's Change: choose another design on the sheet.
    pub fn ko_change_design(&mut self) {
        self.ko.setup = None;
        if self.tools.pick == Pick::Garment {
            self.tools.pick = Pick::None;
        }
        self.select(None);
        self.message = Some("Click a design on the sheet.".into());
    }

    /// The shirt chip's Change (Tune): back to the Shirt step.
    pub fn ko_change_shirt(&mut self) {
        let c = self.ko_choice();
        if c == Choice::Color {
            self.ko.color = self.ko_color_start();
        }
        self.ko_set_setup(Step::Shirt, c);
    }

    /// The eyedropper toggle of the Color step.
    pub fn ko_toggle_dropper(&mut self) {
        self.tools.pick = if self.tools.pick == Pick::Garment {
            Pick::None
        } else {
            Pick::Garment
        };
    }

    /// Set the Color step's shirt color (a pick, the hex field, a recent
    /// swatch or the color picker).
    pub fn ko_set_color(&mut self, rgb: [u8; 3]) {
        self.ko.color = Some(rgb);
        self.ko_set_setup(Step::Color, Choice::Color);
        self.ko_sync_hex();
    }

    /// Remember a shirt color in the recent list (preferences).
    pub fn ko_remember(&mut self, rgb: [u8; 3]) {
        let mut v = self.prefs.prefs.recent_shirts.clone();
        push_front(&mut v, rgb, RECENT_SHIRTS);
        if v != self.prefs.prefs.recent_shirts {
            self.set_prefs(|p| p.recent_shirts = v);
        }
    }

    fn ko_sync_hex(&mut self) {
        if !self.ko.hex_focused {
            let t = self.ko.color.map(to_hex).unwrap_or_default();
            self.ko.hex = TextEdit::new(t.trim_start_matches('#'));
        }
    }

    /// The hex field committed (Enter or leaving it).
    pub fn ko_hex_commit(&mut self) {
        self.ko.hex_focused = false;
        match parse_hex(&self.ko.hex.text) {
            Some(rgb) => self.ko_set_color(rgb),
            None => self.ko_sync_hex(),
        }
    }

    /// A click on the sheet while the Color step's eyedropper is on: the
    /// design's color there (without its knockout) becomes the draft shirt
    /// color. False when no draft is open (the caller applies the pick).
    pub fn ko_pick_draft(&mut self, i: usize, rgb: [u8; 3]) -> bool {
        let drafting = self.ko_drafting();
        self.select(Some(i));
        if !drafting && self.items[i].edits.knockout.is_some() {
            return false;
        }
        self.tools.pick = Pick::None;
        self.ko_set_color(rgb);
        self.ko_remember(rgb);
        self.message = Some(format!(
            "Shirt color {}. Next: Tune applies it.",
            to_hex(rgb)
        ));
        true
    }

    /// A preset: the two thresholds (one undo step).
    pub fn ko_preset(&mut self, p: Preset) {
        let (start, end) = p.values();
        self.edit_knockout(true, |k| {
            k.start = start;
            k.end = end;
        });
    }

    /// Remove: the knockout goes (undoable).
    pub fn ko_remove(&mut self) {
        self.set_knockout(None);
        self.ko.setup = None;
        self.message = Some("Knockout removed. Undo (⌘Z) brings it back.".into());
    }

    /// Preview on shirt: show the sheet on this knockout's shirt color, or
    /// back to the film look.
    pub fn ko_toggle_preview(&mut self) {
        let Some(g) = self
            .item()
            .and_then(|it| it.edits.knockout)
            .map(|k| k.garment)
        else {
            return;
        };
        self.set_garment(if self.print.garment == Some(g) {
            None
        } else {
            Some(g)
        });
    }

    pub fn ko_highlight_on(&self) -> bool {
        !self.ko.no_highlight
    }

    pub fn ko_toggle_highlight(&mut self) {
        self.ko.no_highlight = !self.ko.no_highlight;
    }

    /// A drag on the ramp at `x` (0..1 = difference 0..100 %): the press
    /// grabs the nearer handle; one undo step per drag.
    pub fn ko_ramp_drag(&mut self, phase: rune::Phase, x: f32) {
        let Some(k) = self.item().and_then(|it| it.edits.knockout) else {
            return;
        };
        let x = (x.clamp(0.0, 1.0) * 100.0).round() / 100.0;
        let grab = match (phase, self.ko.grab) {
            (rune::Phase::Down, _) | (_, None) => {
                let (ds, de) = ((x - k.start).abs(), (x - k.end).abs());
                // Both at one spot: pick by side.
                let g = if (ds - de).abs() < 1e-4 {
                    u8::from(x > k.start)
                } else {
                    u8::from(de < ds)
                };
                self.ko.grab = Some(g);
                g
            }
            (_, Some(g)) => g,
        };
        let done = phase == rune::Phase::Up;
        self.edit_knockout(done, |k| {
            if grab == 0 {
                k.start = x.min(k.end);
            } else {
                k.end = x.max(k.start);
            }
        });
        if done {
            self.ko.grab = None;
            self.ko.last_grab = Some(grab);
        }
    }

    /// Double-click a threshold (its label or its handle): back to its
    /// default, the other one left alone.
    pub fn ko_default_threshold(&mut self, which: u8) {
        let d = Knockout::default();
        self.edit_knockout(true, |k| {
            if which == 0 {
                k.start = d.start.min(k.end);
            } else {
                k.end = d.end.max(k.start);
            }
        });
    }

    /// A double-click on the ramp resets the handle just pressed.
    pub fn ko_default_last_handle(&mut self) {
        if let Some(g) = self.ko.last_grab {
            self.ko_default_threshold(g);
        }
    }

    /// The ramp for the selected item's knockout shirt (cached).
    pub fn ko_ramp(&self) -> Option<Arc<Vec<[u8; 3]>>> {
        let it = self.item()?;
        let g = it.edits.knockout?.garment;
        let (wk, img) = self.ko_work(it);
        let mut c = self.ko.cache.borrow_mut();
        if let Some((key, r)) = &c.ramp
            && *key == (wk, g)
        {
            return Some(r.clone());
        }
        let r = Arc::new(ramp(&img, g));
        c.ramp = Some(((wk, g), r.clone()));
        Some(r)
    }

    /// The highlight overlay for item `i` (cached), when it shows: Halftone
    /// tool, Tune step, the switch on, `i` the selected item.
    pub fn ko_highlight(&self, i: usize) -> Option<Pixels> {
        if self.tool != crate::Tool::Halftone
            || !self.ko_highlight_on()
            || self.primary() != Some(i)
            || self.is_multi()
            || self.ko_step() != Step::Tune
        {
            return None;
        }
        let it = self.items.get(i)?;
        let k = it.edits.knockout?;
        let (wk, img) = self.ko_work(it);
        let mut c = self.ko.cache.borrow_mut();
        if let Some((key, p)) = &c.mask
            && *key == (wk, k)
        {
            return Some(p.clone());
        }
        let m = highlight_mask(&img, &k);
        let p = Pixels::from_rgba(m.width(), m.height(), m.into_raw());
        c.mask = Some(((wk, k), p.clone()));
        Some(p)
    }

    fn ko_work(&self, it: &Item) -> (WorkKey, Arc<RgbaImage>) {
        let key = (item_key(it), base_edits(it));
        let mut c = self.ko.cache.borrow_mut();
        if let Some((k, img)) = &c.work
            && *k == key
        {
            return (key, img.clone());
        }
        let img = Arc::new(work_image(it));
        c.work = Some((key, img.clone()));
        (key, img)
    }

    /// The header's status: Off, Setting up, On.
    pub fn ko_status(&self) -> &'static str {
        match self.ko_step() {
            Step::Design => "Off",
            Step::Shirt | Step::Color => "Setting up",
            Step::Tune => "On",
        }
    }
}

/// Screen choices of the Fade pattern tiles: the three halftone shapes,
/// then FM (error diffusion).
pub const SCREENS: [&str; 4] = ["Dots", "Lines", "Grid", "FM"];

pub fn screen_index(s: Screen) -> usize {
    use opendtf_rip::art_halftone::Pattern;
    match s {
        Screen::Halftone {
            pattern: Pattern::Lines,
            ..
        } => 1,
        Screen::Halftone {
            pattern: Pattern::Grid,
            ..
        } => 2,
        Screen::Halftone { .. } => 0,
        Screen::Diffusion => 3,
    }
}

/// The screen for choice `i`, keeping the current frequency and angle.
pub fn screen_for(i: usize, cur: Screen) -> Screen {
    use opendtf_rip::art_halftone::Pattern;
    let (lpi, angle_deg) = match cur {
        Screen::Halftone { lpi, angle_deg, .. } => (lpi, angle_deg),
        Screen::Diffusion => (knockout::DEFAULT_LPI, knockout::DEFAULT_ANGLE),
    };
    let pattern = match i {
        1 => Pattern::Lines,
        2 => Pattern::Grid,
        3 => return Screen::Diffusion,
        _ => Pattern::Dots,
    };
    Screen::Halftone {
        pattern,
        lpi,
        angle_deg,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Item, Tool};

    /// A ramp from black to white, opaque, 200 × 100 px over 2 × 1 in.
    fn state() -> State {
        let mut s = State::default();
        let img = image::RgbaImage::from_fn(200, 100, |x, _| {
            let v = (x * 255 / 199) as u8;
            image::Rgba([v, v, v, 255])
        });
        s.items.push(Item::new("ramp.png", img, 50.8));
        s.tool = Tool::Halftone;
        s
    }

    #[test]
    fn the_step_follows_the_selection_and_the_knockout() {
        let mut s = state();
        assert_eq!(s.ko_step(), Step::Design, "nothing selected");
        assert_eq!(s.ko_status(), "Off");
        s.select(Some(0));
        assert_eq!(
            s.ko_step(),
            Step::Shirt,
            "a new knockout starts with the shirt"
        );
        assert_eq!(s.ko_status(), "Setting up");
        assert_eq!(s.ko_choice(), Choice::Black);
        // Choosing is a draft: nothing changes until Next.
        let steps = s.undo.len();
        s.ko_choose(Choice::White);
        assert!(s.items[0].edits.knockout.is_none());
        assert_eq!(s.undo.len(), steps);
        s.ko_next();
        assert_eq!(s.ko_step(), Step::Tune);
        assert_eq!(s.ko_status(), "On");
        assert_eq!(s.items[0].edits.knockout.unwrap().garment, knockout::WHITE);
        assert_eq!(s.undo.len(), steps + 1, "one undo step");
        // Deselect and select again: an existing knockout opens on Tune.
        s.select(None);
        assert_eq!(s.ko_step(), Step::Design);
        s.select(Some(0));
        assert_eq!(s.ko_step(), Step::Tune);
        // Change goes back to the Shirt step with the current shirt.
        s.ko_change_shirt();
        assert_eq!(s.ko_step(), Step::Shirt);
        assert_eq!(s.ko_choice(), Choice::White);
        // Back returns to Tune without changing anything.
        s.ko_back();
        assert_eq!(s.ko_step(), Step::Tune);
    }

    #[test]
    fn color_arms_the_eyedropper_and_a_pick_is_a_draft() {
        let mut s = state();
        s.select(Some(0));
        s.ko_choose(Choice::Color);
        assert_eq!(s.ko_step(), Step::Color);
        assert_eq!(s.tools.pick, Pick::Garment, "auto-armed");
        // Esc stops picking and keeps the step.
        s.escape();
        assert_eq!(s.tools.pick, Pick::None);
        assert_eq!(s.ko_step(), Step::Color);
        assert_eq!(s.tool, Tool::Halftone, "Esc cancels the pick, not the tool");
        // A click on the sheet picks the draft color, nothing applied yet.
        s.ko_toggle_dropper();
        s.pick_garment(0, 0.995, 0.5);
        assert_eq!(s.tools.pick, Pick::None);
        let c = s.ko.color.expect("picked");
        assert!(c[0] > 240);
        assert!(s.items[0].edits.knockout.is_none());
        assert_eq!(s.prefs.prefs.recent_shirts[0], c, "remembered");
        assert_eq!(s.ko.hex.text, to_hex(c).trim_start_matches('#'));
        // The hex field sets it too.
        s.ko.hex = TextEdit::new("2E4A6B");
        s.ko_hex_commit();
        assert_eq!(s.ko.color, Some([0x2e, 0x4a, 0x6b]));
        s.ko_next();
        assert_eq!(
            s.items[0].edits.knockout.unwrap().garment,
            [0x2e, 0x4a, 0x6b]
        );
        assert_eq!(s.prefs.prefs.recent_shirts[0], [0x2e, 0x4a, 0x6b]);
        assert_eq!(s.ko_step(), Step::Tune);
    }

    #[test]
    fn back_from_a_new_shirt_returns_to_choosing_a_design() {
        let mut s = state();
        s.select(Some(0));
        s.ko_choose(Choice::Color);
        s.ko_back();
        assert_eq!(s.ko_step(), Step::Shirt);
        assert_eq!(s.tools.pick, Pick::None);
        s.ko_back();
        assert_eq!(s.ko_step(), Step::Design);
        assert!(s.items[0].edits.knockout.is_none());
    }

    #[test]
    fn presets_set_the_thresholds_and_a_manual_change_clears_them() {
        let mut s = state();
        s.select(Some(0));
        s.ko_next();
        assert_eq!(
            Preset::of(&s.items[0].edits.knockout.unwrap()),
            Some(Preset::Balanced)
        );
        assert_eq!(
            Preset::Balanced.values(),
            (knockout::DEFAULT_START, knockout::DEFAULT_END)
        );
        for p in Preset::ALL {
            let (a, b) = p.values();
            assert!(a < b, "removed below, solid above");
            s.ko_preset(p);
            let k = s.items[0].edits.knockout.unwrap();
            assert_eq!((k.start, k.end), (a, b));
            assert_eq!(Preset::of(&k), Some(p));
        }
        // Subtle drops less than Balanced, Strong more.
        assert!(Preset::Subtle.values().0 < Preset::Balanced.values().0);
        assert!(Preset::Strong.values().0 > Preset::Balanced.values().0);
        // A ramp drag (one undo step) deselects the preset.
        let steps = s.undo.len();
        s.ko_ramp_drag(rune::Phase::Down, 0.31);
        s.ko_ramp_drag(rune::Phase::Move, 0.33);
        s.ko_ramp_drag(rune::Phase::Up, 0.33);
        assert_eq!(s.undo.len(), steps + 1);
        let k = s.items[0].edits.knockout.unwrap();
        assert_eq!(Preset::of(&k), None);
        // Strong is (0.20, 0.60): 0.31 is nearer the start handle.
        assert!((k.start - 0.33).abs() < 1e-6, "{}", k.start);
        assert_eq!(k.end, 0.60);
        // The start never passes the end.
        s.ko_ramp_drag(rune::Phase::Down, 0.30);
        s.ko_ramp_drag(rune::Phase::Up, 0.95);
        let k = s.items[0].edits.knockout.unwrap();
        assert!(k.start <= k.end);
        // Undo brings the preset back.
        assert!(s.undo());
        assert!(s.undo());
        assert_eq!(
            Preset::of(&s.items[0].edits.knockout.unwrap()),
            Some(Preset::Strong)
        );
    }

    #[test]
    fn double_click_resets_one_threshold_and_remove() {
        let mut s = state();
        s.select(Some(0));
        s.ko_choose(Choice::White);
        s.ko_next();
        s.ko_preset(Preset::Strong);
        s.edit_knockout(true, |k| k.screen = Screen::Diffusion);
        // Double-click "Shirt shows": only the start goes back.
        s.ko_default_threshold(0);
        let k = s.items[0].edits.knockout.unwrap();
        assert_eq!(k.start, Knockout::default().start);
        assert_eq!(k.end, 0.60, "the other threshold stays");
        assert_eq!(k.screen, Screen::Diffusion, "the pattern stays");
        assert_eq!(k.garment, knockout::WHITE, "same shirt");
        // A handle drag, then a double-click on the ramp resets that handle.
        s.ko_ramp_drag(rune::Phase::Down, 0.58);
        s.ko_ramp_drag(rune::Phase::Up, 0.70);
        assert_eq!(s.items[0].edits.knockout.unwrap().end, 0.70);
        s.ko_default_last_handle();
        let k = s.items[0].edits.knockout.unwrap();
        assert_eq!(k.end, Knockout::default().end);
        assert!(s.undo(), "undoable");
        assert_eq!(s.items[0].edits.knockout.unwrap().end, 0.70);
        s.ko_remove();
        assert!(s.items[0].edits.knockout.is_none());
        assert_eq!(s.ko_step(), Step::Shirt);
        assert!(s.undo(), "undoable");
        assert!(s.items[0].edits.knockout.is_some());
        assert_eq!(s.ko_step(), Step::Tune);
    }

    #[test]
    fn the_ramp_runs_from_the_shirt_to_the_farthest_color() {
        // Navy design colors: a dark blue near the shirt and an orange far away.
        let img = RgbaImage::from_fn(100, 10, |x, _| {
            if x < 50 {
                image::Rgba([40, 60, 100, 255])
            } else if x < 90 {
                image::Rgba([230, 140, 40, 255])
            } else {
                image::Rgba([255, 255, 255, 0])
            }
        });
        let shirt = [0x2e, 0x4a, 0x6b];
        let r = ramp(&img, shirt);
        assert_eq!(r.len(), RAMP_BINS);
        let dist = |c: [u8; 3]| {
            c.iter()
                .zip(shirt)
                .map(|(a, b)| (*a as i32 - b as i32).abs())
                .sum::<i32>()
        };
        assert!(dist(r[0]) < 30, "starts at the shirt: {:?}", r[0]);
        assert_eq!(
            r[RAMP_BINS - 1],
            [230, 140, 40],
            "ends at the farthest color"
        );
        // Transparent pixels don't count.
        assert!(r.iter().all(|c| *c != [255, 255, 255]));
        // A black shirt on the gray ramp: monotonic gray.
        let g = RgbaImage::from_fn(256, 1, |x, _| image::Rgba([x as u8, x as u8, x as u8, 255]));
        let r = ramp(&g, knockout::BLACK);
        assert!(r.windows(2).all(|w| w[1][0] >= w[0][0]));
    }

    #[test]
    fn the_highlight_marks_what_drops_and_never_prints() {
        let mut s = state();
        s.select(Some(0));
        s.ko_next(); // black shirt, balanced
        let k = s.items[0].edits.knockout.unwrap();
        let src = s.items[0].proxy.clone();
        let m = highlight_mask(&src, &k);
        assert!(m.get_pixel(0, 50).0[3] > 100, "black drops: strong pink");
        assert_eq!(m.get_pixel(199, 50).0[3], 0, "white stays: no pink");
        assert_eq!(&m.get_pixel(0, 50).0[..3], &HIGHLIGHT);
        assert!(s.ko_highlight(0).is_some(), "on by default while tuning");
        // The highlight changes nothing that prints.
        s.items[0].process_now();
        let on = s.items[0].image.clone();
        let edits = s.items[0].edits;
        s.ko_toggle_highlight();
        assert!(s.ko_highlight(0).is_none());
        s.items[0].process_now();
        assert_eq!(s.items[0].edits, edits);
        assert_eq!(*s.items[0].image, *on);
        // Not shown outside the Halftone tool.
        s.ko_toggle_highlight();
        s.tool = Tool::Select;
        assert!(s.ko_highlight(0).is_none());
    }

    #[test]
    fn preview_on_shirt_toggles_the_garment_preview() {
        let mut s = state();
        s.select(Some(0));
        s.ko_choose(Choice::White);
        s.ko_next();
        s.ko_toggle_preview();
        assert_eq!(s.print.garment, Some(knockout::WHITE));
        s.ko_toggle_preview();
        assert_eq!(s.print.garment, None);
    }

    /// The panel itself: each step's controls, clicks through the flow,
    /// and the pink overlay on the sheet only while tuning.
    #[test]
    fn the_panel_walks_through_the_steps() {
        use rune::{Env, Runtime};
        let mut s = state();
        s.preview_folded = true;
        let mut rt = Runtime::new(s, crate::view::view, (1440.0, 1200.0), Env::new(true, 1.0));
        rt.frame(0.0);
        let has = |rt: &Runtime<State>, key: &str| {
            rt.elements()
                .into_iter()
                .any(|e| !e.exiting && e.key.as_deref() == Some(key))
        };
        let click = |rt: &mut Runtime<State>, key: &str| {
            let r = rt
                .elements()
                .into_iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("no {key}"))
                .rect;
            let (x, y) = (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            // Let the layout settle (sections animate their height).
            for _ in 0..40 {
                rt.frame(1.0 / 60.0);
            }
        };
        assert!(has(&rt, "ko-empty"), "nothing selected");
        rt.state.select(Some(0));
        for _ in 0..40 {
            rt.frame(1.0 / 60.0);
        }
        assert!(has(&rt, "ko-design"));
        click(&mut rt, "ko-shirt-white");
        assert_eq!(rt.state.ko_choice(), Choice::White);
        assert!(!has(&rt, "ko-highlight-overlay"));
        click(&mut rt, "ko-next");
        assert_eq!(rt.state.ko_step(), Step::Tune);
        assert!(has(&rt, "ko-ramp"));
        assert!(
            has(&rt, "ko-highlight-overlay"),
            "highlight on while tuning"
        );
        click(&mut rt, "ko-preset-2");
        assert_eq!(
            Preset::of(&rt.state.items[0].edits.knockout.unwrap()),
            Some(Preset::Strong)
        );
        click(&mut rt, "ko-pattern-3");
        assert_eq!(
            rt.state.items[0].edits.knockout.unwrap().screen,
            Screen::Diffusion
        );
        click(&mut rt, "ko-highlight");
        assert!(!rt.state.ko_highlight_on());
        assert!(!has(&rt, "ko-highlight-overlay"));
        click(&mut rt, "ko-remove");
        assert!(rt.state.items[0].edits.knockout.is_none());
        assert!(has(&rt, "ko-shirt-black"), "back to the Shirt step");
    }
}
