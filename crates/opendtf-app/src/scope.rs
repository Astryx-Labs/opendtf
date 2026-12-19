//! What the Preview panel describes and how it steers the canvas: the
//! histogram's scope (the primary selected item, or the whole sheet), the
//! ink use aggregated over that scope, and the navigator (the visible part
//! of the sheet, click to jump, drag to pan).
//!
//! Histograms are made with each item's display image, off the UI thread
//! (the live proxy worker and the full-resolution worker make one beside
//! the image), so this only combines them.

use opendtf_rip::histogram::Histogram;

use crate::render::Ink;
use crate::{Item, State, pan};

/// Ink use over the Preview panel's scope.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InkStats {
    /// Mean ink per channel K C M Y, percent of the artwork area.
    pub channels: [f32; 4],
    /// Share of the artwork area under white, percent.
    pub white: f32,
    /// Total ink: area-weighted mean of C + M + Y + K, percent.
    pub total: f32,
    /// The heaviest spot anywhere in the scope, percent.
    pub max: f32,
}

/// Combine per-item ink use, weighting each by its artwork area. `None`
/// when nothing in the list has ink.
pub fn aggregate_ink<'a>(parts: impl IntoIterator<Item = &'a Ink>) -> Option<InkStats> {
    let mut area = 0.0f32;
    let mut ch = [0.0f32; 4];
    let mut white = 0.0f32;
    let mut max = 0.0f32;
    for ink in parts {
        let a = ink.area_mm2;
        if a <= 0.0 {
            continue;
        }
        area += a;
        for (o, v) in ch.iter_mut().zip(ink.channels) {
            *o += v * a;
        }
        white += ink.white * a;
        max = max.max(ink.max);
    }
    (area > 0.0).then(|| {
        let channels = ch.map(|v| v / area);
        InkStats {
            channels,
            white: white / area,
            total: channels.iter().sum(),
            max,
        }
    })
}

/// The total ink limit the ink bars are marked against, percent, and where
/// it comes from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InkLimit {
    pub pct: f32,
    /// From the loaded printer profile (else the built-in conversion's).
    pub profile: bool,
}

impl State {
    /// The item the Preview panel describes: the primary selected item, or
    /// `None` for the whole sheet.
    pub fn scope_item(&self) -> Option<usize> {
        self.primary()
    }

    /// The items the Preview panel describes.
    pub fn scope_items(&self) -> Vec<&Item> {
        match self.scope_item() {
            Some(i) => vec![&self.items[i]],
            None => self.items.iter().collect(),
        }
    }

    /// "night-bridge.jpg" or "Whole sheet · 3 items".
    pub fn scope_caption(&self) -> String {
        match self.scope_item() {
            Some(i) => self.items[i].name.clone(),
            None => {
                let n = self.items.len();
                format!(
                    "Whole sheet · {n} {}",
                    if n == 1 { "item" } else { "items" }
                )
            }
        }
    }

    /// The histogram of what the canvas shows for the scope: the edited
    /// artwork (the untouched one while Before is held), or every item
    /// combined by printed area.
    pub fn scope_histogram(&self) -> Histogram {
        if let Some(i) = self.scope_item() {
            let it = &self.items[i];
            let before = self.before_view && self.tool.edits();
            return if before {
                (*it.src_hist).clone()
            } else {
                (*it.hist).clone()
            };
        }
        Histogram::combine(
            self.items
                .iter()
                .map(|it| (it.hist.as_ref(), it.w_mm * it.h_mm())),
        )
    }

    /// Ink use over the scope from the finished print previews, and how
    /// many items in it are still waiting for theirs.
    pub fn ink_stats(&self) -> (Option<InkStats>, usize) {
        let items = self.scope_items();
        let waiting = items.iter().filter(|it| it.preview.is_none()).count();
        let stats = aggregate_ink(
            items
                .iter()
                .filter_map(|it| it.preview.as_ref().map(|p| &p.ink)),
        );
        (stats, waiting)
    }

    /// The profile's total ink limit when one is loaded and applied; else
    /// the built-in conversion's.
    pub fn ink_limit(&self) -> InkLimit {
        let profile = self
            .color
            .printer
            .as_ref()
            .and_then(|p| p.calibration.as_ref())
            .and_then(|c| c.total_ink_limit)
            .filter(|_| self.color.ink_limit);
        match profile {
            Some(pct) => InkLimit { pct, profile: true },
            None => InkLimit {
                pct: opendtf_rip::job::JobOptions::default().ink_limit as f32,
                profile: false,
            },
        }
    }

    // ── navigator ─────────────────────────────────────────────────────

    /// The part of the sheet the canvas shows, mm (x, y, w, h); `None`
    /// before the canvas has been measured.
    pub fn visible_mm(&self) -> Option<[f32; 4]> {
        let [w, h] = self.view_size;
        (w > 0.0 && h > 0.0)
            .then(|| pan::visible_mm(self.pan, self.zoom, self.view_size, self.ruler_w()))
    }

    /// Navigator click: center the canvas on sheet point `mm`.
    pub fn center_view_on(&mut self, mm: [f32; 2]) {
        if self.view_size[0] <= 0.0 {
            return;
        }
        let p = pan::center_on(mm, self.zoom, self.view_size, self.ruler_w());
        self.pan_to(p);
    }

    /// A drag on the navigator, in sheet mm. A press outside the viewport
    /// rectangle jumps there first; then the rectangle follows the pointer.
    pub fn nav_drag(&mut self, phase: rune::Phase, start: [f32; 2], now: [f32; 2]) {
        match phase {
            rune::Phase::Down => {
                let inside = self.visible_mm().is_some_and(|v| {
                    (v[0]..=v[0] + v[2]).contains(&start[0])
                        && (v[1]..=v[1] + v[3]).contains(&start[1])
                });
                if !inside {
                    self.center_view_on(start);
                }
                self.nav_grab = Some(self.pan);
            }
            rune::Phase::Move => {
                if let Some(p0) = self.nav_grab {
                    let z = self.zoom;
                    self.pan_to([
                        p0[0] - (now[0] - start[0]) * z,
                        p0[1] - (now[1] - start[1]) * z,
                    ]);
                }
            }
            rune::Phase::Up => self.nav_grab = None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Tool, scenes};

    fn ink(ch: [f32; 4], white: f32, max: f32, area: f32) -> Ink {
        Ink {
            channels: ch,
            white,
            max,
            area_mm2: area,
            ..Default::default()
        }
    }

    #[test]
    fn ink_use_is_weighted_by_artwork_area() {
        let a = ink([10.0, 20.0, 30.0, 40.0], 100.0, 150.0, 300.0);
        let b = ink([50.0, 0.0, 0.0, 0.0], 60.0, 90.0, 100.0);
        let none = ink([99.0; 4], 99.0, 999.0, 0.0);
        let s = aggregate_ink([&a, &b, &none]).unwrap();
        // K: (10·300 + 50·100) / 400 = 20.
        assert!((s.channels[0] - 20.0).abs() < 1e-4, "{s:?}");
        assert!((s.channels[1] - 15.0).abs() < 1e-4);
        assert!((s.white - 90.0).abs() < 1e-4);
        // Total = 0.75 · 100 + 0.25 · 50.
        assert!((s.total - 87.5).abs() < 1e-3);
        assert_eq!(s.max, 150.0, "the heaviest spot anywhere");
        assert!(aggregate_ink([&none]).is_none());
        assert!(aggregate_ink([]).is_none());
    }

    #[test]
    fn the_scope_is_the_selection_or_the_whole_sheet() {
        let mut s = State::default();
        scenes::two_photos(&mut s);
        scenes::render_all_now(&mut s);
        assert_eq!(s.scope_item(), None);
        assert_eq!(s.scope_caption(), "Whole sheet · 2 items");
        let both = s.scope_histogram();
        s.select(Some(1));
        assert_eq!(s.scope_caption(), "harbour-lights.jpg");
        let one = s.scope_histogram();
        assert_eq!(one, *s.items[1].hist);
        assert_ne!(one, both, "the sheet mixes in the other photo");
        // The sheet combines both by printed area.
        let (a, b) = (&s.items[0], &s.items[1]);
        let want = Histogram::combine([
            (a.hist.as_ref(), a.w_mm * a.h_mm()),
            (b.hist.as_ref(), b.w_mm * b.h_mm()),
        ]);
        assert_eq!(both, want);
        // Several selected: the primary.
        s.set_selection(vec![1, 0]);
        assert_eq!(s.scope_caption(), "night-bridge.jpg");
        // Ink: one item's, then both.
        let (one_ink, waiting) = s.ink_stats();
        assert_eq!(waiting, 0);
        let want = aggregate_ink([&s.items[0].preview.as_ref().unwrap().ink]).unwrap();
        assert_eq!(one_ink.unwrap(), want);
        s.select(None);
        let (all, _) = s.ink_stats();
        assert_ne!(all.unwrap(), want);
        assert!(all.unwrap().total > 0.0);
    }

    #[test]
    fn before_shows_the_untouched_histogram_while_editing() {
        let mut s = State::default();
        scenes::add_photo(&mut s);
        s.set_tool(Tool::Adjust);
        s.edit_selected(|e| e.adjust.exposure = 2.0);
        scenes::render_all_now(&mut s);
        let after = s.scope_histogram();
        assert!(after.mean_luma() > s.items[0].src_hist.mean_luma() + 10.0);
        s.before_view = true;
        assert_eq!(s.scope_histogram(), *s.items[0].src_hist);
    }

    #[test]
    fn the_print_preview_is_one_click_away_and_image_is_the_default() {
        let mut s = State::default();
        assert_eq!(s.preview(), 0, "Image by default");
        assert!(s.shows_image());
        s.toggle_print_preview();
        assert_eq!(s.preview(), 1);
        assert!(!s.shows_image());
        s.set_preview(3);
        assert_eq!(crate::PREVIEWS[s.preview()], "K");
        // A new sheet (fresh state) starts in Image again.
        assert_eq!(State::default().preview(), 0);
    }

    #[test]
    fn the_limit_is_the_profiles_or_the_built_in_one() {
        let s = State::default();
        assert_eq!(
            s.ink_limit(),
            InkLimit {
                pct: 180.0,
                profile: false
            }
        );
    }

    #[test]
    fn navigator_click_centers_and_drag_pans() {
        let mut s = State::default();
        scenes::two_photos(&mut s);
        s.view_size = [820.0, 700.0];
        s.zoom = 4.0;
        s.pan = [0.0, 0.0];
        let v = s.visible_mm().unwrap();
        // A click far from the rectangle centers the view there.
        s.nav_drag(rune::Phase::Down, [200.0, 300.0], [200.0, 300.0]);
        let c = s.visible_mm().unwrap();
        assert!((c[0] + c[2] / 2.0 - 200.0).abs() < 0.01, "{c:?}");
        assert!((c[1] + c[3] / 2.0 - 300.0).abs() < 0.01, "{c:?}");
        // Dragging 10 mm right and 5 down moves the rectangle with it.
        s.nav_drag(rune::Phase::Move, [200.0, 300.0], [210.0, 305.0]);
        let d = s.visible_mm().unwrap();
        assert!((d[0] - c[0] - 10.0).abs() < 0.01 && (d[1] - c[1] - 5.0).abs() < 0.01);
        s.nav_drag(rune::Phase::Up, [200.0, 300.0], [210.0, 305.0]);
        assert!(s.nav_grab.is_none());
        // A press inside the rectangle grabs it without jumping.
        let before = s.pan;
        let inside = [d[0] + 3.0, d[1] + 3.0];
        s.nav_drag(rune::Phase::Down, inside, inside);
        assert_eq!(s.pan, before);
        s.nav_drag(rune::Phase::Move, inside, [inside[0] - 20.0, inside[1]]);
        let e = s.visible_mm().unwrap();
        assert!((e[0] - (d[0] - 20.0)).abs() < 0.01);
        assert_eq!(e[2], v[2], "panning keeps the size");
    }

    #[test]
    fn clicking_the_navigator_in_the_window_moves_the_view() {
        use rune::{Env, Runtime};
        let mut s = State::default();
        scenes::two_photos(&mut s);
        s.zoom = 5.0;
        let mut rt = Runtime::new(s, crate::view::view, (1440.0, 900.0), Env::new(true, 1.0));
        for _ in 0..90 {
            rt.frame(1.0 / 60.0);
        }
        let nav = rt
            .elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some("navigator"))
            .expect("navigator")
            .rect;
        // Click three quarters across and halfway down the sheet.
        let (x, y) = (nav[0] + nav[2] * 0.75, nav[1] + nav[3] * 0.5);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1.0 / 60.0);
        let st = &rt.state;
        let v = st.visible_mm().expect("measured");
        let want = [st.roll_mm * 0.75, st.length_mm() * 0.5];
        assert!((v[0] + v[2] / 2.0 - want[0]).abs() < 2.0, "{v:?} {want:?}");
        assert!((v[1] + v[3] / 2.0 - want[1]).abs() < 2.0, "{v:?} {want:?}");
        // The rectangle is drawn where the view is.
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.key.as_deref() == Some("nav-view"))
        );
    }
}
