//! Canvas view math: where the sheet sits in the canvas for a pan offset and
//! zoom, zooming about a point, fitting, keeping the sheet reachable, and the
//! ruler ticks, which are drawn from the same origin so their numbers follow
//! the sheet. All in canvas ("stage") points, origin at its top-left.

/// Space between the rulers (or the canvas edge) and the sheet at pan 0.
pub const GAP: f32 = 16.0;
/// How much of the sheet panning always leaves in view.
pub const KEEP: f32 = 64.0;

/// Where the sheet's top-left sits at pan 0: past the ruler and a gap.
pub fn inset(ruler: f32) -> f32 {
    ruler + GAP
}

/// The sheet's top-left in canvas points.
pub fn origin(pan: [f32; 2], ruler: f32) -> [f32; 2] {
    let i = inset(ruler);
    [i + pan[0], i + pan[1]]
}

/// A canvas point as a sheet position in mm (marquee, hit-testing).
pub fn to_sheet_mm(p: [f32; 2], pan: [f32; 2], ruler: f32, zoom: f32) -> [f32; 2] {
    let o = origin(pan, ruler);
    [(p[0] - o[0]) / zoom, (p[1] - o[1]) / zoom]
}

/// A pan that keeps at least [`KEEP`] points of the sheet (`sheet` = its
/// size in points) in the canvas (`view`) beside the rulers. An unmeasured
/// canvas (zero size) clamps nothing.
pub fn clamp(pan: [f32; 2], sheet: [f32; 2], view: [f32; 2], ruler: f32) -> [f32; 2] {
    let i = inset(ruler);
    let mut out = pan;
    for a in 0..2 {
        if view[a] <= 0.0 {
            continue;
        }
        // origin in [ruler + KEEP - sheet, view - KEEP]
        let hi = view[a] - KEEP - i;
        let lo = (ruler + KEEP - sheet[a] - i).min(hi);
        out[a] = pan[a].clamp(lo, hi);
    }
    out
}

/// Zoom by `k` (clamped to `min..=max`) keeping the sheet point under `p`
/// where it is. Returns the new zoom and pan.
pub fn zoom_about(
    zoom: f32,
    pan: [f32; 2],
    k: f32,
    p: [f32; 2],
    ruler: f32,
    (min, max): (f32, f32),
) -> (f32, [f32; 2]) {
    let z = (zoom * k).clamp(min, max);
    let o = origin(pan, ruler);
    let i = inset(ruler);
    let mut out = [0.0; 2];
    for a in 0..2 {
        let mm = (p[a] - o[a]) / zoom;
        out[a] = p[a] - mm * z - i;
    }
    (z, out)
}

/// Fit the media width into a canvas `view_w` wide: the zoom and a pan that
/// centers the sheet across and shows its top.
pub fn fit(view_w: f32, roll_mm: f32, ruler: f32, (min, max): (f32, f32)) -> (f32, [f32; 2]) {
    let z = ((view_w - ruler - 2.0 * GAP - 40.0) / roll_mm).clamp(min, max);
    let left = ruler + (view_w - ruler - roll_mm * z) / 2.0;
    (z, [left - inset(ruler), 0.0])
}

/// The part of the sheet the canvas shows (beside the rulers), in mm:
/// x, y, w, h. May reach past the sheet's edges.
pub fn visible_mm(pan: [f32; 2], zoom: f32, view: [f32; 2], ruler: f32) -> [f32; 4] {
    let a = to_sheet_mm([ruler, ruler], pan, ruler, zoom);
    [
        a[0],
        a[1],
        (view[0] - ruler).max(0.0) / zoom,
        (view[1] - ruler).max(0.0) / zoom,
    ]
}

/// The pan that puts sheet point `mm` in the middle of the canvas area
/// beside the rulers (the navigator's click).
pub fn center_on(mm: [f32; 2], zoom: f32, view: [f32; 2], ruler: f32) -> [f32; 2] {
    let i = inset(ruler);
    std::array::from_fn(|a| ruler + (view[a] - ruler) / 2.0 - mm[a] * zoom - i)
}

/// The navigator's scale (points per mm) and size for a sheet of `sheet`
/// mm fitted inside `max` points, keeping its aspect.
pub fn nav_fit(sheet: [f32; 2], max: [f32; 2]) -> (f32, [f32; 2]) {
    let k = (max[0] / sheet[0].max(1.0)).min(max[1] / sheet[1].max(1.0));
    (k, [sheet[0] * k, sheet[1] * k])
}

/// Margin around fitted content (each side), canvas points.
pub const FIT_MARGIN: f32 = 28.0;

/// Fit a rectangle of the sheet (`r` = x, y, w, h mm) into the canvas
/// (`view` points) like a photo editor: the largest zoom that shows all of
/// it with [`FIT_MARGIN`] around, centered both ways in the area beside the
/// rulers. Returns the zoom and pan.
pub fn fit_rect(
    view: [f32; 2],
    r: [f32; 4],
    ruler: f32,
    (min, max): (f32, f32),
) -> (f32, [f32; 2]) {
    let avail = [view[0] - ruler, view[1] - ruler];
    let zx = (avail[0] - 2.0 * FIT_MARGIN) / r[2].max(1e-3);
    let zy = (avail[1] - 2.0 * FIT_MARGIN) / r[3].max(1e-3);
    let z = zx.min(zy).clamp(min, max);
    let i = inset(ruler);
    let pan = [
        ruler + avail[0] / 2.0 - (r[0] + r[2] / 2.0) * z - i,
        ruler + avail[1] / 2.0 - (r[1] + r[3] / 2.0) * z - i,
    ];
    (z, pan)
}

/// One ruler tick: `at` canvas points along the ruler, a long (labeled
/// scale) tick or a short one, and its number if it carries one.
#[derive(Debug, Clone, PartialEq)]
pub struct Tick {
    pub at: f32,
    pub big: bool,
    pub label: Option<String>,
}

/// The ticks over a sheet `len_mm` long whose start is at `origin` points,
/// that fall within `0..=view` points. Inches label whole inches with
/// quarter ticks; mm label every 50 with 10 mm ticks. Labels thin out so
/// they stay `label_gap` points apart; short ticks go when closer than 4.
pub fn ticks(
    origin: f32,
    zoom: f32,
    len_mm: f32,
    view: f32,
    inch: bool,
    label_gap: f32,
) -> Vec<Tick> {
    let (major, minor): (f32, f32) = if inch {
        (25.4, 25.4 / 4.0)
    } else {
        (50.0, 10.0)
    };
    let ratio = (major / minor).round() as i32;
    let every = ((label_gap / (major * zoom)).ceil() as i32).max(1);
    let last = ((len_mm + 0.1) / minor).floor() as i32;
    // Only the visible stretch: a sheet can be meters long.
    let first = ((-origin / zoom / minor).floor() as i32).max(0);
    let mut out = Vec::new();
    for n in first..=last {
        let v = n as f32 * minor;
        let at = origin + v * zoom;
        if at > view + 1.0 {
            break;
        }
        if at < -1.0 {
            continue;
        }
        let big = n % ratio == 0;
        if !big && minor * zoom < 4.0 {
            continue;
        }
        let label = (big && (n / ratio) % every == 0).then(|| {
            if inch {
                format!("{:.0}", v / 25.4)
            } else {
                format!("{v:.0}")
            }
        });
        out.push(Tick { at, big, label });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const Z: (f32, f32) = (0.2, 40.0);

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    #[test]
    fn origin_moves_with_the_pan_and_maps_back_to_mm() {
        let r = 26.0;
        assert_eq!(origin([0.0, 0.0], r), [r + GAP, r + GAP]);
        assert_eq!(origin([-100.0, 40.0], r), [r + GAP - 100.0, r + GAP + 40.0]);
        // The point 30 mm, 20 mm into the sheet at zoom 4, panned.
        let pan = [-250.0, -75.0];
        let o = origin(pan, r);
        let p = [o[0] + 30.0 * 4.0, o[1] + 20.0 * 4.0];
        let mm = to_sheet_mm(p, pan, r, 4.0);
        assert!(close(mm[0], 30.0) && close(mm[1], 20.0), "{mm:?}");
    }

    #[test]
    fn zooming_about_a_point_keeps_it_under_the_pointer() {
        let (r, pan, p) = (26.0, [-40.0, 12.0], [300.0, 220.0]);
        let before = to_sheet_mm(p, pan, r, 2.0);
        let (z, pan2) = zoom_about(2.0, pan, 1.5, p, r, Z);
        assert!(close(z, 3.0));
        let after = to_sheet_mm(p, pan2, r, z);
        assert!(close(before[0], after[0]) && close(before[1], after[1]));
        // Clamped zoom: the point still stays put.
        let (z, pan3) = zoom_about(30.0, pan, 4.0, p, r, Z);
        assert_eq!(z, 40.0);
        let after = to_sheet_mm(p, pan3, r, z);
        let before = to_sheet_mm(p, pan, r, 30.0);
        assert!(close(before[0], after[0]) && close(before[1], after[1]));
    }

    #[test]
    fn fit_centers_the_sheet_across() {
        let r = 26.0;
        let (z, pan) = fit(1000.0, 300.0, r, Z);
        let o = origin(pan, r);
        let right = o[0] + 300.0 * z;
        // Equal space either side of the sheet, right of the ruler.
        assert!(close(o[0] - r, 1000.0 - right), "{o:?} {right}");
        assert_eq!(pan[1], 0.0);
    }

    fn centered(view: [f32; 2], r: [f32; 4], z: f32, pan: [f32; 2], ruler: f32) -> bool {
        let o = origin(pan, ruler);
        let (l, t) = (o[0] + r[0] * z, o[1] + r[1] * z);
        let (rr, b) = (l + r[2] * z, t + r[3] * z);
        close(l - ruler, view[0] - rr) && close(t - ruler, view[1] - b)
    }

    #[test]
    fn fit_shows_a_tall_sheet_whole_and_centered() {
        // 13 in × 40 in in a landscape canvas: height decides the zoom.
        let (r, view) = (22.0, [900.0, 700.0]);
        let sheet = [0.0, 0.0, 330.2, 1016.0];
        let (z, pan) = fit_rect(view, sheet, r, Z);
        assert!(close(sheet[3] * z, view[1] - r - 2.0 * FIT_MARGIN), "{z}");
        assert!(sheet[2] * z < view[0] - r - 2.0 * FIT_MARGIN);
        assert!(centered(view, sheet, z, pan, r));
    }

    #[test]
    fn fit_shows_a_wide_sheet_whole_and_centered() {
        let (r, view) = (22.0, [900.0, 700.0]);
        let sheet = [0.0, 0.0, 610.0, 100.0];
        let (z, pan) = fit_rect(view, sheet, r, Z);
        assert!(close(sheet[2] * z, view[0] - r - 2.0 * FIT_MARGIN), "{z}");
        assert!(centered(view, sheet, z, pan, r));
        // A part of the sheet (a selection) centers the same way.
        let sel = [120.0, 300.0, 80.0, 40.0];
        let (z, pan) = fit_rect(view, sel, r, Z);
        assert!(centered(view, sel, z, pan, r));
    }

    #[test]
    fn panning_never_loses_the_sheet() {
        let (r, sheet, view) = (26.0, [800.0, 1200.0], [1000.0, 700.0]);
        // Far right / down: the sheet's left/top edge stays KEEP inside.
        let p = clamp([5000.0, 5000.0], sheet, view, r);
        let o = origin(p, r);
        assert!(close(o[0], view[0] - KEEP) && close(o[1], view[1] - KEEP));
        // Far left / up: KEEP of its right/bottom edge stays past the ruler.
        let p = clamp([-5000.0, -5000.0], sheet, view, r);
        let o = origin(p, r);
        assert!(close(o[0] + sheet[0], r + KEEP) && close(o[1] + sheet[1], r + KEEP));
        // In range: untouched. Unmeasured: untouched.
        assert_eq!(clamp([-30.0, 10.0], sheet, view, r), [-30.0, 10.0]);
        assert_eq!(clamp([9e4, 9e4], sheet, [0.0, 0.0], r), [9e4, 9e4]);
        // A canvas smaller than KEEP doesn't panic.
        let _ = clamp([0.0, 0.0], sheet, [50.0, 50.0], r);
    }

    #[test]
    fn ruler_numbers_follow_the_sheet() {
        let z = 2.0;
        let at = |pan_x: f32| {
            let o = origin([pan_x, 0.0], 26.0)[0];
            let t = ticks(o, z, 600.0, 1000.0, false, 40.0);
            let hundred = t
                .iter()
                .find(|t| t.label.as_deref() == Some("100"))
                .map(|t| t.at);
            (o, t, hundred)
        };
        let (o0, t0, f0) = at(0.0);
        assert_eq!(t0[0].at, o0);
        assert_eq!(t0[0].label.as_deref(), Some("0"));
        assert!(close(f0.unwrap(), o0 + 200.0));
        // Pan left 160: every number moves with the sheet, and the
        // off-screen start drops out.
        let (o1, t1, f1) = at(-160.0);
        assert!(close(f1.unwrap(), f0.unwrap() - 160.0));
        assert!(t1.iter().all(|t| t.at >= -1.0));
        assert!(t1.iter().all(|t| t.label.as_deref() != Some("0")));
        assert!(close(o1, o0 - 160.0));
        // Ticks stop at the view's end and at the sheet's end.
        assert!(t1.iter().all(|t| t.at <= 1001.0));
        let (_, t2, _) = at(-1000.0);
        assert!(t2.last().unwrap().at <= origin([-1000.0, 0.0], 26.0)[0] + 600.0 * z + 0.01);
    }

    #[test]
    fn ruler_labels_thin_out_when_zoomed_out() {
        // 50 mm at 0.3 pt/mm = 15 pt: label every 3rd major tick for 40 pt.
        let t = ticks(0.0, 0.3, 1000.0, 1000.0, false, 40.0);
        let labels: Vec<_> = t.iter().filter_map(|t| t.label.clone()).collect();
        assert_eq!(&labels[..3], ["0", "150", "300"]);
        // Short ticks hidden when under 4 pt apart.
        assert!(t.iter().all(|t| t.big));
        let t = ticks(0.0, 2.0, 25.4, 1000.0, true, 30.0);
        assert_eq!(t.len(), 5, "quarter inches: {t:?}");
        assert_eq!(t[4].label.as_deref(), Some("1"));
    }

    #[test]
    fn the_navigator_rectangle_is_what_the_canvas_shows() {
        let (r, view) = (22.0, [820.0, 700.0]);
        // At pan 0 and zoom 2, the canvas starts GAP points before the
        // sheet and shows (view - ruler) / zoom mm.
        let v = visible_mm([0.0, 0.0], 2.0, view, r);
        assert!(close(v[0], -GAP / 2.0) && close(v[1], -GAP / 2.0), "{v:?}");
        assert!(close(v[2], (820.0 - r) / 2.0) && close(v[3], (700.0 - r) / 2.0));
        // Panning left by 200 points moves the rectangle 100 mm right.
        let v2 = visible_mm([-200.0, 0.0], 2.0, view, r);
        assert!(close(v2[0] - v[0], 100.0) && close(v2[1], v[1]));
        // Zooming in shrinks it.
        let v3 = visible_mm([0.0, 0.0], 4.0, view, r);
        assert!(close(v3[2], v[2] / 2.0));
        // Centering on a point puts it in the middle of the rectangle.
        for (mm, z) in [
            ([100.0, 250.0], 3.0),
            ([0.0, 0.0], 0.5),
            ([310.0, 40.0], 8.0),
        ] {
            let pan = center_on(mm, z, view, r);
            let v = visible_mm(pan, z, view, r);
            assert!(close(v[0] + v[2] / 2.0, mm[0]), "{mm:?} {v:?}");
            assert!(close(v[1] + v[3] / 2.0, mm[1]), "{mm:?} {v:?}");
        }
        // The navigator keeps the sheet's aspect inside its box.
        let (k, size) = nav_fit([330.2, 1016.0], [292.0, 180.0]);
        assert!(close(size[1], 180.0) && size[0] < 292.0 && close(k, 180.0 / 1016.0));
        let (k, size) = nav_fit([330.2, 200.0], [292.0, 180.0]);
        assert!(close(size[0], 292.0) && close(k, 292.0 / 330.2));
    }
}
