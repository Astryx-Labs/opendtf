//! The knockout part of the Halftone & knockout panel (Halftone tool):
//! how much of the design drops out (presets and the ramp with its two
//! thresholds), the pink "Highlight dropped areas" overlay, and the recent
//! shirt colors. The shirt, the look and the shared screen: `look.rs`.
//!
//! The two thresholds are the knockout's `start` and `end`
//! ([`opendtf_rip::knockout::Knockout`]): a pixel whose difference to the
//! shirt is at or below `start` is removed completely (the shirt shows),
//! at or above `end` it prints solid, and in between it fades through the
//! halftone screen.
//!
//! The ramp under the thresholds (the design's own colors from the shirt
//! color to the farthest one) and the highlight are made from a small copy
//! of the artwork with every edit but the knockout, cached per item, and are
//! view-only: nothing here reaches the print.

use std::sync::Arc;

use image::RgbaImage;
use opendtf_rip::knockout::{self, Knockout};
use rune::Pixels;

use crate::colorpick::push_front;
use crate::{Item, State, edit};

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
    /// "Highlight dropped areas on the sheet" (off: no overlay). On by
    /// default.
    pub no_highlight: bool,
    /// The ramp handle being dragged: 0 = start, 1 = end.
    pub grab: Option<u8>,
    /// The handle last pressed (a double-click on the ramp resets it).
    pub last_grab: Option<u8>,
    /// The Fade curve editor is open.
    pub curve_open: bool,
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
    /// Remember a shirt color in the recent list (preferences).
    pub fn ko_remember(&mut self, rgb: [u8; 3]) {
        let mut v = self.prefs.prefs.recent_shirts.clone();
        push_front(&mut v, rgb, RECENT_SHIRTS);
        if v != self.prefs.prefs.recent_shirts {
            self.set_prefs(|p| p.recent_shirts = v);
        }
    }

    /// A preset: the two thresholds (one undo step).
    pub fn ko_preset(&mut self, p: Preset) {
        let (start, end) = p.values();
        self.edit_knockout(true, |k| {
            k.start = start;
            k.end = end;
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
    /// tool, a knockout on, the switch on, `i` the selected item.
    pub fn ko_highlight(&self, i: usize) -> Option<Pixels> {
        if self.tool != crate::Tool::Halftone
            || !self.ko_highlight_on()
            || self.primary() != Some(i)
            || self.is_multi()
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::look::Look;
    use crate::{Item, Tool};
    use opendtf_rip::knockout::Screen;

    /// A ramp from black to white, opaque, 200 × 100 px over 2 × 1 in,
    /// selected, with the Halftone tool.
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

    /// [`state`] knocked out for `shirt`.
    fn knocked(shirt: [u8; 3]) -> State {
        let mut s = state();
        s.set_shirt(Some(shirt));
        s.set_look(Look::Knockout);
        s
    }

    #[test]
    fn presets_set_the_thresholds_and_a_manual_change_clears_them() {
        let mut s = knocked(knockout::BLACK);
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
    fn double_click_resets_one_threshold() {
        let mut s = knocked(knockout::WHITE);
        s.ko_preset(Preset::Strong);
        s.halftone_live(true, |h| h.pattern = crate::FM);
        // Double-click "Shirt shows": only the start goes back.
        s.ko_default_threshold(0);
        let k = s.items[0].edits.knockout.unwrap();
        assert_eq!(k.start, Knockout::default().start);
        assert_eq!(k.end, 0.60, "the other threshold stays");
        assert_eq!(k.screen, Screen::Diffusion, "the screen stays");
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
        let mut s = knocked(knockout::BLACK);
        let k = s.items[0].edits.knockout.unwrap();
        let src = s.items[0].proxy.clone();
        let m = highlight_mask(&src, &k);
        assert!(m.get_pixel(0, 50).0[3] > 100, "black drops: strong pink");
        assert_eq!(m.get_pixel(199, 50).0[3], 0, "white stays: no pink");
        assert_eq!(&m.get_pixel(0, 50).0[..3], &HIGHLIGHT);
        assert!(s.ko_highlight(0).is_some(), "on by default");
        // The highlight changes nothing that prints.
        s.items[0].process_now();
        let on = s.items[0].image.clone();
        let edits = s.items[0].edits;
        s.ko_toggle_highlight();
        assert!(s.ko_highlight(0).is_none());
        s.items[0].process_now();
        assert_eq!(s.items[0].edits, edits);
        assert_eq!(*s.items[0].image, *on);
        // Not shown outside the Halftone tool, nor without a knockout.
        s.ko_toggle_highlight();
        s.tool = Tool::Select;
        assert!(s.ko_highlight(0).is_none());
        s.tool = Tool::Halftone;
        s.set_look(Look::Halftone);
        assert!(s.ko_highlight(0).is_none());
    }
}
