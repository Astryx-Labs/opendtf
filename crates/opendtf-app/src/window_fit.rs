//! Keeps the main window inside the usable part of a screen: never under
//! the Windows taskbar (on any edge), the macOS menu bar or Dock, or a
//! Linux panel, and never with its title bar out of reach.
//!
//! Why: on Windows the window is created at `CW_USEDEFAULT` (Windows'
//! cascade position) and only then sized to the requested 1440 × 900
//! points, with no check against the monitor's work area, so on a
//! 1920 × 1080 screen with a 48 px taskbar its bottom could land under the
//! taskbar, and on a 1366 × 768 laptop the window was taller than the screen.
//!
//! The fix has two parts, both through Rune's public API:
//! - `App::centered()` places the window inside the work area before it
//!   first shows (Rune clamps the position, not the size);
//! - on the first placement Rune reports ([`on_placement`]), a frame that
//!   isn't fully inside some screen's work area is shrunk and moved onto
//!   one with `Tx::set_window_frame`, or maximized when even the work area
//!   is smaller than [`MIN_SIZE`].
//!
//! The math is pure ([`fit_new_window`], [`fit_restored`]) and works in
//! physical desktop pixels, the space Rune's `WindowPlacement` and
//! `Display::work_area` report, so per-monitor DPI is just each screen's
//! scale.

use std::sync::atomic::{AtomicBool, Ordering};

/// The smallest window (in points) the app is still comfortable to use at.
/// A work area smaller than this opens the window maximized instead.
pub const MIN_SIZE: (f32, f32) = (1024.0, 640.0);

/// A rectangle in physical desktop pixels (top-down; origins may be negative).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: u32, h: u32) -> Self {
        Self { x, y, w, h }
    }

    fn right(self) -> i64 {
        i64::from(self.x) + i64::from(self.w)
    }

    fn bottom(self) -> i64 {
        i64::from(self.y) + i64::from(self.h)
    }

    /// Whether `inner` lies entirely inside `self`.
    pub fn contains(self, inner: Rect) -> bool {
        inner.x >= self.x
            && inner.y >= self.y
            && inner.right() <= self.right()
            && inner.bottom() <= self.bottom()
    }

    /// The area `self` and `other` share, in square pixels.
    pub fn overlap(self, other: Rect) -> i64 {
        let w = self.right().min(other.right()) - i64::from(self.x.max(other.x));
        let h = self.bottom().min(other.bottom()) - i64::from(self.y.max(other.y));
        w.max(0) * h.max(0)
    }
}

/// One connected screen: its full bounds, its work area (without the
/// taskbar, menu bar, Dock or panels) and its scale (1.0 = 96 DPI on
/// Windows, 1.25 = 125 %).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Screen {
    pub monitor: Rect,
    pub work: Rect,
    pub scale: f64,
    pub primary: bool,
}

/// What to do with the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    /// It's fine where it is.
    Keep,
    /// Move and resize its content to this rectangle (physical pixels).
    Frame(Rect),
    /// The work area is smaller than [`MIN_SIZE`]: maximize.
    Maximize,
}

fn valid_scale(scale: f64) -> f64 {
    if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    }
}

/// `size` points in physical pixels at `scale`.
pub fn to_physical(size: (f32, f32), scale: f64) -> (u32, u32) {
    let s = valid_scale(scale);
    let px = |v: f32| (f64::from(v.max(1.0)) * s).round() as u32;
    (px(size.0), px(size.1))
}

/// Whether `work` is too small for a window of `min` points at `scale`.
fn below_min(work: Rect, min: (f32, f32), scale: f64) -> bool {
    let (mw, mh) = to_physical(min, scale);
    work.w < mw || work.h < mh
}

/// A new window of `size` pixels on `screen`: shrunk to its work area and
/// centered in it, or maximized when the work area is below `min` points.
pub fn fit_new_window(size: (u32, u32), min: (f32, f32), screen: Screen) -> Fit {
    let work = screen.work;
    if below_min(work, min, screen.scale) {
        return Fit::Maximize;
    }
    let (w, h) = (
        size.0.clamp(1, work.w.max(1)),
        size.1.clamp(1, work.h.max(1)),
    );
    let x = work.x + ((work.w - w) / 2) as i32;
    let y = work.y + ((work.h - h) / 2) as i32;
    Fit::Frame(Rect::new(x, y, w, h))
}

/// The screen a frame belongs to: the one whose monitor holds most of it,
/// else (it is on no connected monitor) the primary one.
fn screen_for(frame: Rect, screens: &[Screen]) -> Option<(Screen, bool)> {
    let best = screens
        .iter()
        .map(|s| (s.monitor.overlap(frame), s))
        .filter(|(area, _)| *area > 0)
        .max_by_key(|(area, _)| *area);
    if let Some((_, s)) = best {
        return Some((*s, true));
    }
    let primary = screens
        .iter()
        .find(|s| s.primary)
        .or_else(|| screens.first())?;
    Some((*primary, false))
}

/// A window whose content is at `frame` (restored, or wherever the system
/// put it): kept when it is entirely inside some screen's work area;
/// otherwise shrunk to fit and moved just far enough to be inside the work
/// area of the screen it is mostly on (its title bar is then reachable), or
/// centered on the primary screen when it is on none (a disconnected
/// monitor). Maximized when that work area is below `min` points.
pub fn fit_restored(frame: Rect, min: (f32, f32), screens: &[Screen]) -> Fit {
    if screens.iter().any(|s| s.work.contains(frame)) {
        return Fit::Keep;
    }
    let Some((screen, on_it)) = screen_for(frame, screens) else {
        return Fit::Keep;
    };
    if !on_it {
        return fit_new_window((frame.w, frame.h), min, screen);
    }
    let work = screen.work;
    if below_min(work, min, screen.scale) {
        return Fit::Maximize;
    }
    let (w, h) = (
        frame.w.clamp(1, work.w.max(1)),
        frame.h.clamp(1, work.h.max(1)),
    );
    let clamp = |pos: i32, start: i32, span: u32, len: u32| -> i32 {
        let max = i64::from(start) + i64::from(span) - i64::from(len);
        i64::from(pos).clamp(i64::from(start), max.max(i64::from(start))) as i32
    };
    Fit::Frame(Rect::new(
        clamp(frame.x, work.x, work.w, w),
        clamp(frame.y, work.y, work.h, h),
        w,
        h,
    ))
}

/// `rect` (physical pixels) as `Tx::set_window_frame`'s logical frame
/// `[x, y, w, h]` at `scale`.
pub fn to_logical_frame(rect: Rect, scale: f64) -> [f32; 4] {
    let s = valid_scale(scale);
    let f = |v: f64| (v / s) as f32;
    [
        f(f64::from(rect.x)),
        f(f64::from(rect.y)),
        f(f64::from(rect.w)),
        f(f64::from(rect.h)),
    ]
}

/// The window's content rectangle from Rune's placement.
pub fn content_rect(p: &rune::WindowPlacement) -> Rect {
    Rect::new(
        p.content_position.0,
        p.content_position.1,
        p.content_size.0,
        p.content_size.1,
    )
}

/// Rune's displays as [`Screen`]s.
pub fn screens(displays: &[rune::Display]) -> Vec<Screen> {
    displays
        .iter()
        .map(|d| {
            let ((wx, wy), (ww, wh)) = d.work_area();
            Screen {
                monitor: Rect::new(d.position.0, d.position.1, d.size.0, d.size.1),
                work: Rect::new(wx, wy, ww, wh),
                scale: d.scale,
                primary: d.primary,
            }
        })
        .collect()
}

/// The scale `Tx::set_window_frame` converts a frame for `target` with:
/// the window's own scale on Windows and X11 (Rune multiplies by it there),
/// the target screen's on macOS (global points per display).
fn frame_scale(window_scale: f64, target: Option<Screen>) -> f64 {
    if cfg!(target_os = "macos") {
        target.map_or(window_scale, |s| s.scale)
    } else {
        window_scale
    }
}

/// Whether the launch check has run (once per process: later placements
/// are the user's own moves, which are theirs to make).
static CHECKED: AtomicBool = AtomicBool::new(false);

/// `App::on_placement`: on the first placement after the window shows, move
/// it fully inside a work area if it isn't. Never redraws (returns false).
pub fn on_placement<S>(_: &mut S, placement: rune::WindowPlacement, tx: &mut rune::Tx) -> bool {
    if CHECKED.swap(true, Ordering::Relaxed) {
        return false;
    }
    if placement.maximized || placement.minimized || placement.full_screen {
        return false;
    }
    let mut screens = screens(&rune::displays());
    if screens.is_empty()
        && let (Some((mp, ms)), Some((wp, ws))) = (placement.display, placement.work_area)
    {
        screens.push(Screen {
            monitor: Rect::new(mp.0, mp.1, ms.0, ms.1),
            work: Rect::new(wp.0, wp.1, ws.0, ws.1),
            scale: placement.scale,
            primary: true,
        });
    }
    apply(
        fit_restored(content_rect(&placement), MIN_SIZE, &screens),
        &placement,
        &screens,
        tx,
    );
    false
}

fn apply(fit: Fit, placement: &rune::WindowPlacement, screens: &[Screen], tx: &mut rune::Tx) {
    match fit {
        Fit::Keep => {}
        Fit::Maximize => {
            if !tx.window_maximized() {
                tx.toggle_maximized();
            }
        }
        Fit::Frame(rect) => {
            let target = screens.iter().copied().find(|s| s.work.contains(rect));
            tx.instant();
            tx.set_window_frame(to_logical_frame(rect, frame_scale(placement.scale, target)));
        }
    }
}

// ── reopening where it was closed ────────────────────────────────────

/// The window's place, saved in the preferences when it moves or resizes
/// (debounced) and at quit: Rune's [`rune::WindowPlacement`] in physical
/// desktop pixels, with the display it was on. Never minimized (a
/// minimized window reopens normally).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SavedWindow {
    /// The outer frame's top-left.
    pub position: (i32, i32),
    /// The content size.
    pub size: (u32, u32),
    pub scale: f64,
    pub maximized: bool,
    pub full_screen: bool,
    /// While maximized or full screen: the frame it returns to (Windows).
    pub restore: Option<((i32, i32), (u32, u32))>,
    /// The display it was on: position and size.
    pub display: Option<((i32, i32), (u32, u32))>,
}

impl SavedWindow {
    /// What to save for a placement (`None` while minimized: keep the last).
    pub fn from_placement(p: &rune::WindowPlacement) -> Option<SavedWindow> {
        if p.minimized || p.content_size.0 == 0 || p.content_size.1 == 0 {
            return None;
        }
        Some(SavedWindow {
            position: p.position,
            size: p.content_size,
            scale: p.scale,
            maximized: p.maximized,
            full_screen: p.full_screen,
            restore: p.restore,
            display: p.display,
        })
    }

    fn placement(&self) -> rune::WindowPlacement {
        rune::WindowPlacement {
            position: self.position,
            content_position: self.position,
            content_size: self.size,
            scale: self.scale,
            maximized: self.maximized,
            minimized: false,
            full_screen: self.full_screen,
            restore: self.restore,
            display: self.display,
            work_area: None,
        }
    }
}

/// How to reopen a saved window on today's `screens` (`None`: open as a
/// new window does, centered by window_fit):
/// - the display it was on is gone or changed resolution: `None`;
/// - smaller than [`MIN_SIZE`] at its scale: `None`;
/// - not fully inside a work area (off-screen, under the taskbar or the
///   menu bar): moved and shrunk into the work area of the screen it is
///   mostly on ([`fit_restored`]), or maximized when that is below the
///   minimum;
/// - maximized or full screen: reopens that way (on the saved frame);
/// - `screens` unknown (empty, before any window exists): as saved; the
///   first placement check ([`on_placement`]) still fits it after it shows.
pub fn restore_plan(saved: &SavedWindow, screens: &[Screen]) -> Option<rune::WindowPlacement> {
    let (mw, mh) = to_physical(MIN_SIZE, saved.scale);
    let (frame_pos, frame_size) = match (saved.maximized || saved.full_screen, saved.restore) {
        (true, Some(r)) => r,
        _ => (saved.position, saved.size),
    };
    if frame_size.0 < mw || frame_size.1 < mh {
        return None;
    }
    let mut p = saved.placement();
    if screens.is_empty() {
        return Some(p);
    }
    if let Some((dp, ds)) = saved.display
        && !screens
            .iter()
            .any(|s| s.monitor == Rect::new(dp.0, dp.1, ds.0, ds.1))
    {
        return None;
    }
    let frame = Rect::new(frame_pos.0, frame_pos.1, frame_size.0, frame_size.1);
    match fit_restored(frame, MIN_SIZE, screens) {
        Fit::Keep => {}
        Fit::Frame(r) => {
            p.position = (r.x, r.y);
            p.content_position = (r.x, r.y);
            p.content_size = (r.w, r.h);
            p.restore = None;
        }
        Fit::Maximize => p.maximized = true,
    }
    Some(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved(pos: (i32, i32), size: (u32, u32), display: Rect) -> SavedWindow {
        SavedWindow {
            position: pos,
            size,
            scale: 1.0,
            maximized: false,
            full_screen: false,
            restore: None,
            display: Some(((display.x, display.y), (display.w, display.h))),
        }
    }

    #[test]
    fn a_window_reopens_where_it_was() {
        let s = hd_bottom_taskbar();
        let w = saved((100, 50), (1400, 900), s.monitor);
        let p = restore_plan(&w, &[s]).unwrap();
        assert_eq!((p.position, p.content_size), ((100, 50), (1400, 900)));
        assert!(!p.minimized);
    }

    #[test]
    fn a_window_under_the_taskbar_or_off_screen_is_pulled_in() {
        let s = hd_bottom_taskbar();
        // Bottom under the 48 px taskbar: moved up, same size.
        let p = restore_plan(&saved((100, 200), (1400, 900), s.monitor), &[s]).unwrap();
        assert_eq!((p.position, p.content_size), ((100, 132), (1400, 900)));
        // Taller than the work area: shrunk to it.
        let p = restore_plan(&saved((0, 0), (1900, 1080), s.monitor), &[s]).unwrap();
        assert!(s.work.contains(Rect::new(
            p.position.0,
            p.position.1,
            p.content_size.0,
            p.content_size.1
        )));
    }

    #[test]
    fn a_gone_display_or_a_new_resolution_opens_it_as_new() {
        let s = hd_bottom_taskbar();
        // Saved on a second monitor that's unplugged now.
        let gone = Rect::new(1920, 0, 2560, 1440);
        assert_eq!(
            restore_plan(&saved((2000, 100), (1400, 900), gone), &[s]),
            None
        );
        // The same monitor at another resolution.
        let old = Rect::new(0, 0, 2560, 1440);
        assert_eq!(
            restore_plan(&saved((100, 100), (1400, 900), old), &[s]),
            None
        );
    }

    #[test]
    fn too_small_maximized_full_screen_and_unknown_screens() {
        let s = hd_bottom_taskbar();
        // Below the minimum: as new.
        assert_eq!(
            restore_plan(&saved((10, 10), (800, 500), s.monitor), &[s]),
            None
        );
        // Maximized reopens maximized, its restore frame checked.
        let mut m = saved((0, 0), (1920, 1032), s.monitor);
        m.maximized = true;
        m.restore = Some(((100, 50), (1400, 900)));
        let p = restore_plan(&m, &[s]).unwrap();
        assert!(p.maximized && !p.full_screen);
        let mut f = m;
        f.maximized = false;
        f.full_screen = true;
        assert!(restore_plan(&f, &[s]).unwrap().full_screen);
        // No screens known yet: as saved (the first placement check fits it).
        let w = saved((5000, 5000), (1400, 900), s.monitor);
        assert_eq!(restore_plan(&w, &[]).unwrap().position, (5000, 5000));
    }

    #[test]
    fn a_minimized_placement_is_never_saved() {
        let p = rune::WindowPlacement {
            content_size: (1400, 900),
            minimized: true,
            ..Default::default()
        };
        assert_eq!(SavedWindow::from_placement(&p), None);
        let p = rune::WindowPlacement {
            content_size: (1400, 900),
            ..Default::default()
        };
        assert!(SavedWindow::from_placement(&p).is_some());
    }

    const REQUESTED: (f32, f32) = (1440.0, 900.0);

    fn screen(monitor: Rect, work: Rect, scale: f64) -> Screen {
        Screen {
            monitor,
            work,
            scale,
            primary: true,
        }
    }

    /// 1920 × 1080 at 100 % with a 48 px taskbar at the bottom.
    fn hd_bottom_taskbar() -> Screen {
        screen(
            Rect::new(0, 0, 1920, 1080),
            Rect::new(0, 0, 1920, 1032),
            1.0,
        )
    }

    fn frame(fit: Fit) -> Rect {
        match fit {
            Fit::Frame(r) => r,
            other => panic!("expected a frame, got {other:?}"),
        }
    }

    #[test]
    fn hd_with_a_bottom_taskbar_fits_and_centers() {
        let s = hd_bottom_taskbar();
        let r = frame(fit_new_window(to_physical(REQUESTED, s.scale), MIN_SIZE, s));
        assert_eq!(r, Rect::new(240, 66, 1440, 900));
        assert!(s.work.contains(r));
        // Centered: the same space on both sides.
        assert_eq!(r.x - s.work.x, (s.work.right() - r.right()) as i32);
        assert_eq!(r.y - s.work.y, (s.work.bottom() - r.bottom()) as i32);
    }

    #[test]
    fn the_reported_bug_frame_is_pulled_out_from_under_the_taskbar() {
        // Where Windows' cascade put it: bottom edge at 1110, under the taskbar.
        let s = hd_bottom_taskbar();
        let r = frame(fit_restored(Rect::new(130, 210, 1440, 900), MIN_SIZE, &[s]));
        assert_eq!(r, Rect::new(130, 132, 1440, 900));
        assert_eq!(r.bottom(), 1032);
    }

    #[test]
    fn a_window_already_inside_the_work_area_is_kept() {
        let s = hd_bottom_taskbar();
        assert_eq!(
            fit_restored(Rect::new(240, 33, 1440, 900), MIN_SIZE, &[s]),
            Fit::Keep
        );
    }

    #[test]
    fn laptop_1366_by_768_at_100_percent_shrinks_to_the_work_area() {
        let s = screen(Rect::new(0, 0, 1366, 768), Rect::new(0, 0, 1366, 728), 1.0);
        let r = frame(fit_new_window(to_physical(REQUESTED, s.scale), MIN_SIZE, s));
        assert_eq!(r, Rect::new(0, 0, 1366, 728));
        // A frame Windows made taller than the screen is shrunk the same way.
        let r = frame(fit_restored(Rect::new(26, 26, 1440, 900), MIN_SIZE, &[s]));
        assert_eq!(r, Rect::new(0, 0, 1366, 728));
    }

    #[test]
    fn laptop_1366_by_768_at_125_percent_maximizes() {
        // A 60 px taskbar at 125 %: 1093 × 566 points left, below the minimum.
        let s = screen(Rect::new(0, 0, 1366, 768), Rect::new(0, 0, 1366, 708), 1.25);
        assert_eq!(
            fit_new_window(to_physical(REQUESTED, s.scale), MIN_SIZE, s),
            Fit::Maximize
        );
        assert_eq!(
            fit_restored(Rect::new(0, 0, 1800, 1125), MIN_SIZE, &[s]),
            Fit::Maximize
        );
    }

    #[test]
    fn hd_at_125_percent_shrinks_in_pixels() {
        // 1920 × 1080 at 125 %: 1440 × 900 points is 1800 × 1125 px.
        let s = screen(
            Rect::new(0, 0, 1920, 1080),
            Rect::new(0, 0, 1920, 1020),
            1.25,
        );
        let r = frame(fit_new_window(to_physical(REQUESTED, s.scale), MIN_SIZE, s));
        assert_eq!(r, Rect::new(60, 0, 1800, 1020));
        assert_eq!(to_logical_frame(r, s.scale), [48.0, 0.0, 1440.0, 816.0]);
    }

    #[test]
    fn a_left_taskbar_shifts_the_center() {
        let s = screen(
            Rect::new(0, 0, 1920, 1080),
            Rect::new(62, 0, 1858, 1080),
            1.0,
        );
        let r = frame(fit_new_window(to_physical(REQUESTED, s.scale), MIN_SIZE, s));
        assert_eq!(r, Rect::new(271, 90, 1440, 900));
        // A window left behind the taskbar moves right just far enough.
        let r = frame(fit_restored(Rect::new(0, 50, 1440, 900), MIN_SIZE, &[s]));
        assert_eq!(r, Rect::new(62, 50, 1440, 900));
    }

    #[test]
    fn a_top_taskbar_keeps_the_title_bar_below_it() {
        let s = screen(
            Rect::new(0, 0, 1920, 1080),
            Rect::new(0, 48, 1920, 1032),
            1.0,
        );
        let r = frame(fit_new_window(to_physical(REQUESTED, s.scale), MIN_SIZE, s));
        assert_eq!(r, Rect::new(240, 114, 1440, 900));
        let r = frame(fit_restored(Rect::new(100, 0, 1440, 900), MIN_SIZE, &[s]));
        assert_eq!(r.y, 48);
    }

    #[test]
    fn a_frame_on_a_disconnected_monitor_moves_onto_the_primary() {
        // Saved on a second monitor right of the primary that is now gone.
        let primary = hd_bottom_taskbar();
        let r = frame(fit_restored(
            Rect::new(2200, 100, 1440, 900),
            MIN_SIZE,
            &[primary],
        ));
        assert_eq!(r, Rect::new(240, 66, 1440, 900));
    }

    #[test]
    fn a_frame_on_a_connected_second_monitor_stays_there() {
        let primary = hd_bottom_taskbar();
        let second = Screen {
            monitor: Rect::new(1920, 0, 2560, 1440),
            work: Rect::new(1920, 0, 2560, 1400),
            scale: 1.5,
            primary: false,
        };
        let screens = [primary, second];
        assert_eq!(
            fit_restored(Rect::new(2200, 100, 1440, 900), MIN_SIZE, &screens),
            Fit::Keep
        );
        // Half under the second monitor's taskbar: clamped on that monitor.
        let r = frame(fit_restored(
            Rect::new(2200, 900, 1440, 900),
            MIN_SIZE,
            &screens,
        ));
        assert_eq!(r, Rect::new(2200, 500, 1440, 900));
    }

    #[test]
    fn a_frame_half_under_the_taskbar_is_clamped() {
        let s = hd_bottom_taskbar();
        let r = frame(fit_restored(Rect::new(300, 600, 1440, 900), MIN_SIZE, &[s]));
        assert_eq!(r, Rect::new(300, 132, 1440, 900));
        // Dragged partly past the left and top edges: pulled back in.
        let r = frame(fit_restored(
            Rect::new(-500, -40, 1440, 900),
            MIN_SIZE,
            &[s],
        ));
        assert_eq!(r, Rect::new(0, 0, 1440, 900));
    }

    #[test]
    fn a_work_area_below_the_minimum_maximizes() {
        let s = screen(Rect::new(0, 0, 1024, 600), Rect::new(0, 0, 1024, 560), 1.0);
        assert_eq!(fit_new_window((1440, 900), MIN_SIZE, s), Fit::Maximize);
        assert_eq!(
            fit_restored(Rect::new(10, 10, 1440, 900), MIN_SIZE, &[s]),
            Fit::Maximize
        );
    }

    #[test]
    fn no_screens_known_changes_nothing() {
        assert_eq!(
            fit_restored(Rect::new(0, 0, 1440, 900), MIN_SIZE, &[]),
            Fit::Keep
        );
    }

    #[test]
    fn rect_math() {
        let a = Rect::new(0, 0, 100, 100);
        assert!(a.contains(Rect::new(0, 0, 100, 100)));
        assert!(!a.contains(Rect::new(1, 0, 100, 100)));
        assert_eq!(a.overlap(Rect::new(50, 50, 100, 100)), 2500);
        assert_eq!(a.overlap(Rect::new(100, 0, 10, 10)), 0);
        assert_eq!(a.overlap(Rect::new(-10, -10, 5, 5)), 0);
    }

    #[test]
    fn rune_values_convert() {
        assert_eq!(to_physical(REQUESTED, 1.25), (1800, 1125));
        assert_eq!(to_physical(REQUESTED, f64::NAN), (1440, 900));
        assert_eq!(
            to_logical_frame(Rect::new(-100, 50, 1000, 500), 2.0),
            [-50.0, 25.0, 500.0, 250.0]
        );
        let p = rune::WindowPlacement {
            position: (10, 20),
            content_position: (18, 20),
            content_size: (1440, 900),
            scale: 1.0,
            ..Default::default()
        };
        assert_eq!(content_rect(&p), Rect::new(18, 20, 1440, 900));
        let target = Screen {
            monitor: Rect::new(0, 0, 1, 1),
            work: Rect::new(0, 0, 1, 1),
            scale: 2.0,
            primary: false,
        };
        let expect = if cfg!(target_os = "macos") { 2.0 } else { 1.25 };
        assert_eq!(frame_scale(1.25, Some(target)), expect);
        assert_eq!(frame_scale(1.25, None), 1.25);
    }
}
