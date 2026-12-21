//! The Preview panel at the top of the right side (both the editing and
//! the print layouts): what the canvas shows (Image / Print / White / K C M
//! Y, or After / Before while editing), a navigator of the whole sheet with
//! the visible area, and a histogram of the artwork (Image) or the ink use
//! against the total ink limit (Print and the channels).

use opendtf_rip::histogram::{self, BINS, Histogram};

use rune::{Color, Cursor, Drag, El, Shape, SurfaceFit, Tx, canvas_with, col, el, row, text};

use crate::scope::{InkLimit, InkStats};
use crate::view::{c, label, muted, txt};
use crate::view_kit;
use crate::{HistMode, PREVIEWS, State};
use rune_kit::Kit;

/// Content width inside the 320 pt panel.
const INNER: f32 = view_kit::INNER;
const NAV_MAX_H: f32 = 180.0;
const HIST_H: f32 = 90.0;

fn line() -> Color {
    c(0x262a33)
}
fn well() -> Color {
    c(0x0f1115)
}
fn select_col() -> Color {
    c(0x4c8dff)
}
fn warn() -> Color {
    c(0xe5a03c)
}

/// The panel, collapsible like the inspector sections.
pub fn preview_panel(s: &State, k: &Kit, layer: &mut Vec<El>) -> El {
    let open = !s.preview_folded;
    let head = view_kit::header(
        "sec-preview",
        "Preview",
        open,
        (!s.items.is_empty()).then(|| s.scope_caption()),
        |s: &mut State| s.preview_folded = !s.preview_folded,
    );
    let mut body = view_kit::rows().gap(8.0).child(mode_control(s));
    if s.shows_image() || s.layer == 0 {
        body = body.child(garment_control(s, k, layer));
    }
    if s.items.is_empty() {
        body = body.child(view_kit::empty("Add artwork to see it here."));
    } else {
        body = body.child(navigator(s));
        // The histogram is an editing aid: only on the editing panels. The
        // overview keeps the navigator, plus the ink figures in Print /
        // channel views (they matter for printing).
        if s.shows_image() {
            if s.tool.edits() {
                body = body.child(histogram_view(s));
            }
        } else {
            body = body.child(ink_view(s));
        }
    }
    view_kit::section(head, open, body).key("preview-panel")
}

/// "On garment": preview the artwork on a shirt color (Image view, and the
/// Print view's soft proof).
fn garment_control(s: &State, k: &Kit, layer: &mut Vec<El>) -> El {
    let cur = s.print.garment;
    let mut chips = row().gap(6.0).center_y().child(chip(
        "garment-off",
        "Film",
        44.0,
        cur.is_none(),
        "No garment: the artwork on the film".into(),
        |s| s.set_garment(None),
    ));
    for (n, (name, rgb)) in crate::tools::GARMENTS.into_iter().enumerate() {
        let on = cur == Some(rgb);
        chips = chips.child(
            crate::view_edit::swatch(rgb, 20.0)
                .key(format!("garment-{n}"))
                .role("button")
                .label(format!("Preview on {name}"))
                .focusable(true)
                .border(
                    if on { 2.0 } else { 1.0 },
                    if on { select_col() } else { c(0x4a505c) },
                )
                .cursor(Cursor::Pointer)
                .on_press(move |s: &mut State| s.set_garment(Some(rgb))),
        );
    }
    // Any other shirt color: the picker (its swatch shows the custom color).
    let custom = cur.filter(|g| !crate::tools::GARMENTS.iter().any(|(_, c)| c == g));
    let well =
        crate::colorpick::color_well(s, k, layer, crate::colorpick::ColorTarget::Garment, 20.0);
    chips = chips.child(match custom {
        Some(_) => well.border(2.0, select_col()),
        None => well,
    });
    row()
        .w_full()
        .gap(10.0)
        .center_y()
        .child(label("On garment").max_lines(1))
        .child(el().grow(1.0))
        .child(chips)
}

/// Image / Print / White / K C M Y, or After / Before while editing.
fn mode_control(s: &State) -> El {
    if s.tool.edits() {
        return row()
            .w_full()
            .gap(10.0)
            .center_y()
            .child(
                chip_group("before-after")
                    .child(chip(
                        "after",
                        "After",
                        58.0,
                        !s.before_view,
                        "The artwork with the edits".into(),
                        |s| s.before_view = false,
                    ))
                    .child(chip(
                        "before",
                        "Before",
                        58.0,
                        s.before_view,
                        "The artwork as loaded".into(),
                        |s| s.before_view = true,
                    )),
            )
            .help("The print preview (Print) shows after Done".to_string());
    }
    // Seven kit segments don't read at panel width: the two views you
    // switch between most, then the five separations as compact chips.
    let helps = [
        "The edited artwork as it is (⌘Y toggles with Print)",
        "Print simulation: CMYK over the white underbase (⌘Y)",
        "White underbase only",
        "Black ink",
        "Cyan ink",
        "Magenta ink",
        "Yellow ink",
    ];
    let p = s.preview();
    let pick = |i: usize, name: &str, w: f32| {
        chip(
            &format!("preview-{i}"),
            name,
            w,
            p == i,
            format!("{} · {}", helps[i], i + 1),
            move |s| s.set_preview(i),
        )
    };
    let views = chip_group("preview-mode")
        .child(pick(0, PREVIEWS[0], 58.0))
        .child(pick(1, PREVIEWS[1], 58.0));
    let mut inks = chip_group("preview-inks");
    for (n, name) in ["W", "K", "C", "M", "Y"].into_iter().enumerate() {
        inks = inks.child(pick(n + 2, name, 28.0));
    }
    row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(views)
        .child(el().grow(1.0))
        .child(inks)
}

/// A compact segmented group (the kit's segments pad too much for seven
/// options at panel width).
fn chip_group(key: &str) -> El {
    row()
        .key(key.to_string())
        .role("radiogroup")
        .gap(2.0)
        .padding(2.0)
        .radius(8.0)
        .fill(c(0x121419))
        .border(1.0, c(0x2a2e37))
}

/// One option of a [`chip_group`].
fn chip(
    key: &str,
    name: &str,
    w: f32,
    on: bool,
    help: String,
    f: impl Fn(&mut State) + 'static,
) -> El {
    row()
        .key(key.to_string())
        .role("radio")
        .label(name.to_string())
        .focusable(true)
        .w(w)
        .h(24.0)
        .radius(6.0)
        .center()
        .cursor(Cursor::Pointer)
        .fill(if on { c(0x2e333d) } else { c(0x121419) })
        .hover(if on { c(0x343a45) } else { c(0x20242c) })
        .help(help)
        .child(
            text(name.to_string())
                .font(view_kit::BODY)
                .color(if on { txt() } else { muted() }),
        )
        .on_press(move |s: &mut State| f(s))
}

// ── navigator ─────────────────────────────────────────────────────────

/// The whole sheet in the current preview mode, the selection outlined,
/// and the canvas's visible area as a rectangle: click to jump, drag it to pan.
fn navigator(s: &State) -> El {
    let len = s.length_mm();
    let (kz, [w, h]) = crate::pan::nav_fit([s.roll_mm, len], [INNER, NAV_MAX_H]);
    let channel = !s.shows_image() && matches!(s.layer, 2..=5);
    let mut sheet = el()
        .key("navigator")
        .role("img")
        .label("Navigator: click or drag to move the view")
        .size(w, h)
        .fill(if channel {
            c(0xeeeef0)
        } else if let Some(g) = crate::view::garment_backdrop(s) {
            g
        } else {
            c(0x2a2d34)
        })
        .clip_rounded(2.0)
        .cursor(Cursor::Pointer)
        .on_drag(|s: &mut State, d: &mut Drag, tx: &mut Tx| {
            let k = d.w / s.roll_mm.max(1.0);
            if k <= 0.0 {
                return;
            }
            s.nav_drag(d.phase, [d.start_x / k, d.start_y / k], [d.x / k, d.y / k]);
            tx.instant();
        });
    for (i, it) in s.items.iter().enumerate() {
        let (x, y, iw, ih) = (it.x_mm * kz, it.y_mm * kz, it.w_mm * kz, it.h_mm() * kz);
        let body = el().absolute(x, y).size(iw, ih).inert();
        sheet = sheet.child(match crate::view::item_pixels(s, i, it) {
            Some(p) => body.pixels_fit(p, SurfaceFit::Fill),
            None => body
                .fill(c(0x2f333c))
                .pixels_fit(&it.thumb, SurfaceFit::Fit),
        });
    }
    for &i in &s.selection {
        let Some(it) = s.items.get(i) else { continue };
        sheet = sheet.child(
            el().absolute(it.x_mm * kz, it.y_mm * kz)
                .size(it.w_mm * kz, it.h_mm() * kz)
                .border(1.0, select_col().alpha(0.9))
                .inert(),
        );
    }
    if let Some(v) = s.visible_mm() {
        // Clipped to the sheet so the frame always reads, even zoomed out.
        let x0 = (v[0] * kz).max(0.0);
        let y0 = (v[1] * kz).max(0.0);
        let x1 = ((v[0] + v[2]) * kz).min(w);
        let y1 = ((v[1] + v[3]) * kz).min(h);
        if x1 > x0 && y1 > y0 {
            sheet = sheet.child(
                el().key("nav-view")
                    .absolute(x0, y0)
                    .size(x1 - x0, y1 - y0)
                    .border(1.5, c(0xff6b5a))
                    .inert(),
            );
        }
    }
    row().w_full().h(h + 2.0).center().child(
        el().size(w + 2.0, h + 2.0)
            .padding(1.0)
            .radius(3.0)
            .fill(c(0x3a3f4a))
            .child(sheet),
    )
}

// ── histogram (Image mode) ────────────────────────────────────────────

/// Plot colors: single channels, pairs (where two overlap) and all three.
const RED: u32 = 0xd8504c;
const GREEN: u32 = 0x47b462;
const BLUE: u32 = 0x4a7fe0;
const RG: u32 = 0xc9b845;
const GB: u32 = 0x45b0b8;
const RB: u32 = 0xa45cc8;
const GRAY: u32 = 0xa9adb6;

fn histogram_view(s: &State) -> El {
    let h = s.scope_histogram();
    let mode = s.hist_mode;
    let toggle = chip_group("hist-mode")
        .child(chip(
            "hist-rgb",
            "RGB",
            44.0,
            mode == HistMode::Rgb,
            "Red, green and blue overlaid, with the luminance outline".into(),
            |s| s.hist_mode = HistMode::Rgb,
        ))
        .child(chip(
            "hist-luma",
            "Luminance",
            76.0,
            mode == HistMode::Luma,
            "Luminance only".into(),
            |s| s.hist_mode = HistMode::Luma,
        ));
    let pct = |v: f32| v * 100.0;
    let lo = (0..3).map(|c| h.bins[c][0]).fold(0.0f32, f32::max);
    let hi = (0..3).map(|c| h.bins[c][BINS - 1]).fold(0.0f32, f32::max);
    let clip_label = |name: &str, v: f32| {
        let t = text(format!("{name} {:.1}%", pct(v))).font(view_kit::NUM);
        if v > histogram::CLIP {
            t.color(warn())
        } else {
            t.color(muted())
        }
    };
    let plot = {
        let h = h.clone();
        canvas_with(move |[w, ht], _| plot_histogram(&h, mode, w, ht))
            .key("histogram")
            .w_full()
            .h(HIST_H)
    };
    col()
        .w_full()
        .gap(8.0)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(view_kit::group_label("Histogram").pt(0.0).grow(1.0))
                .child(toggle),
        )
        .child(
            el().w_full()
                .h(HIST_H + 2.0)
                .padding(1.0)
                .radius(4.0)
                .fill(well())
                .border(1.0, line())
                .child(plot),
        )
        .child(
            row()
                .w_full()
                .center_y()
                .child(clip_label("Shadows", lo).key("clip-shadows"))
                .child(el().grow(1.0))
                .child(if h.is_empty() {
                    label("No opaque pixels")
                } else {
                    label(format!("Mean {:.0}", h.mean_luma()))
                })
                .child(el().grow(1.0))
                .child(clip_label("Highlights", hi).key("clip-highlights")),
        )
}

/// A light 1-2-1 smoothing so the proxy's sampling noise doesn't read as
/// detail (the clipping indicators use the raw end bins).
fn smooth(b: &[f32; BINS]) -> [f32; BINS] {
    std::array::from_fn(|i| {
        let l = b[i.saturating_sub(1)];
        let r = b[(i + 1).min(BINS - 1)];
        (l + 2.0 * b[i] + r) / 4.0
    })
}

/// The plot's vertical scale, ignoring the two end bins (clipping has its
/// own indicators).
fn plot_scale(chans: &[[f32; BINS]]) -> f32 {
    // A few very tall bins (a dark photo's near-black sky) would flatten
    // the rest: scale to the 98.5th-percentile bin and let peaks run off
    // the top, like a photo editor does.
    let mut v: Vec<f32> = chans
        .iter()
        .flat_map(|c| c[1..BINS - 1].iter().copied())
        .collect();
    v.sort_by(f32::total_cmp);
    let top = v.last().copied().unwrap_or(0.0);
    let m = v
        .get((v.len() as f32 * 0.985) as usize)
        .copied()
        .unwrap_or(top)
        .max(top * 0.25);
    if m > 0.0 { 1.0 / (m * 1.15) } else { 0.0 }
}

/// The filled area under `heights` (0..=1) across `w` × `h`.
fn area(heights: impl Fn(usize) -> f32, w: f32, h: f32) -> Vec<[f32; 2]> {
    let dx = w / BINS as f32;
    let mut pts = Vec::with_capacity(BINS + 2);
    pts.push([0.0, h]);
    for i in 0..BINS {
        pts.push([(i as f32 + 0.5) * dx, h - heights(i).clamp(0.0, 1.0) * h]);
    }
    pts.push([w, h]);
    pts
}

fn plot_histogram(hist: &Histogram, mode: HistMode, w: f32, h: f32) -> Shape {
    let mut sh = Shape::new();
    // Quarter guides.
    for q in 1..4 {
        let x = (w * q as f32 / 4.0).round();
        sh = sh.rect([x, 0.0, 1.0, h], c(0x1c1f26));
    }
    if hist.is_empty() || w <= 0.0 || h <= 0.0 {
        return sh;
    }
    let [r, g, b, l] = [
        smooth(&hist.bins[0]),
        smooth(&hist.bins[1]),
        smooth(&hist.bins[2]),
        smooth(&hist.bins[3]),
    ];
    let luma_line = |k: f32| -> Vec<[f32; 2]> {
        let dx = w / BINS as f32;
        (0..BINS)
            .map(|i| [(i as f32 + 0.5) * dx, h - (l[i] * k).clamp(0.0, 1.0) * h])
            .collect()
    };
    match mode {
        HistMode::Rgb => {
            let k = plot_scale(&[r, g, b, l]);
            // Singles, then pairs where two overlap, then gray where all
            // three do: each spot ends up the color of the channels above it.
            sh = sh
                .fill(area(|i| r[i] * k, w, h), c(RED))
                .fill(area(|i| g[i] * k, w, h), c(GREEN))
                .fill(area(|i| b[i] * k, w, h), c(BLUE))
                .fill(area(|i| r[i].min(g[i]) * k, w, h), c(RG))
                .fill(area(|i| g[i].min(b[i]) * k, w, h), c(GB))
                .fill(area(|i| r[i].min(b[i]) * k, w, h), c(RB))
                .fill(area(|i| r[i].min(g[i]).min(b[i]) * k, w, h), c(GRAY))
                .stroke(luma_line(k), 1.25, c(0xffffff).alpha(0.85));
        }
        HistMode::Luma => {
            let k = plot_scale(&[l]);
            sh = sh
                .fill(area(|i| l[i] * k, w, h), c(0x8c929e).alpha(0.75))
                .stroke(luma_line(k), 1.25, c(0xffffff).alpha(0.9));
        }
    }
    // Clipping indicators: lit in the color of the channels that clip.
    let tri = |sh: Shape, right: bool, on: [bool; 3]| {
        let s = 7.0;
        let pts = if right {
            vec![[w - 3.0, 3.0], [w - 3.0 - s, 3.0], [w - 3.0, 3.0 + s]]
        } else {
            vec![[3.0, 3.0], [3.0 + s, 3.0], [3.0, 3.0 + s]]
        };
        let col = if on.iter().any(|&b| b) {
            let v = |b: bool| if b { 255.0 } else { 70.0 };
            Color::srgb(((v(on[0]) as u32) << 16) | ((v(on[1]) as u32) << 8) | v(on[2]) as u32)
        } else {
            c(0x3a3f4a)
        };
        sh.fill(pts, col)
    };
    let sh = tri(sh, false, hist.clips_shadows());
    tri(sh, true, hist.clips_highlights())
}

// ── ink use (Print and the channel views) ─────────────────────────────

const INK_ROWS: [(&str, u32); 5] = [
    ("Black", 0x2a2a30),
    ("Cyan", 0x00a8e6),
    ("Magenta", 0xe0008c),
    ("Yellow", 0xf9d600),
    ("White", 0xf7f7f7),
];

/// A bar `frac` (0..=1) full, with an optional marker at `mark` (0..=1).
fn bar(frac: f32, color: Color, mark: Option<f32>) -> El {
    canvas_with(move |[w, h], _| {
        let y = (h - 6.0) / 2.0;
        let mut sh = Shape::new()
            .rounded_rect([0.0, y, w, 6.0], 3.0, c(0x23272f))
            .rounded_rect(
                [0.0, y, (w * frac.clamp(0.0, 1.0)).max(0.0), 6.0],
                3.0,
                color,
            );
        if let Some(m) = mark {
            let x = (w * m.clamp(0.0, 1.0)).round() - 1.0;
            sh = sh.rect([x, 0.0, 2.0, h], c(0xe6e8ec));
        }
        sh
    })
    .h(12.0)
    .grow(1.0)
    .shrink()
    .min_w(0.0)
}

/// A right-aligned number column (the inspector's value column).
fn num(t: El) -> El {
    row().w(view_kit::VALUE_W).justify_end().child(t)
}

fn ink_row(name: &str, hex: u32, pct: f32, active: bool) -> El {
    let ink = if hex == 0x2a2a30 { c(0x6b7080) } else { c(hex) };
    row()
        .w_full()
        .h(20.0)
        .gap(view_kit::COL_GAP)
        .center_y()
        .child(
            row()
                .w(view_kit::LABEL_W)
                .gap(6.0)
                .center_y()
                .child(
                    el().size(8.0, 8.0)
                        .radius(4.0)
                        .fill(c(hex))
                        .border(1.0, c(0x4a505c)),
                )
                .child(
                    text(name.to_string())
                        .font(view_kit::BODY)
                        .color(if active { txt() } else { muted() }),
                ),
        )
        .child(bar(pct / 100.0, ink, None))
        .child(num(text(format!("{pct:.0}%"))
            .font(view_kit::NUM)
            .color(txt())))
}

fn ink_view(s: &State) -> El {
    let (stats, waiting) = s.ink_stats();
    let limit = s.ink_limit();
    let mut body = view_kit::rows().gap(4.0).key("ink-bars").child(
        row()
            .w_full()
            .center_y()
            .child(view_kit::group_label("Ink use").grow(1.0))
            .child(
                text("% of artwork area")
                    .font(view_kit::CAPTION)
                    .color(muted())
                    .pt(6.0),
            ),
    );
    let Some(st) = stats else {
        return body.child(view_kit::empty(if waiting > 0 {
            "Rendering the print preview…"
        } else {
            "No ink: nothing opaque to print."
        }));
    };
    // Rows in the familiar C M Y K order, then White.
    let active = match s.layer {
        1 => Some(4),
        2 => Some(0),
        3 => Some(1),
        4 => Some(2),
        5 => Some(3),
        _ => None,
    };
    for ch in [1usize, 2, 3, 0, 4] {
        let (name, hex) = INK_ROWS[ch];
        let pct = if ch == 4 { st.white } else { st.channels[ch] };
        body = body.child(ink_row(name, hex, pct, active.is_none_or(|a| a == ch)));
    }
    body.child(el().w_full().h(1.0).fill(line()).my(2.0))
        .child(totals(&st, limit).help(if limit.profile {
            format!("Ink limit {:.0}% from the printer profile", limit.pct)
        } else {
            format!("Ink limit {:.0}% (built-in conversion)", limit.pct)
        }))
        .children((waiting > 0).then(|| {
            view_kit::note(format!(
                "Rendering {waiting} more preview{}…",
                if waiting == 1 { "" } else { "s" }
            ))
        }))
}

/// Total and max ink, on one scale with the limit marked.
fn totals(st: &InkStats, limit: InkLimit) -> El {
    let scale = (limit.pct * 1.5).max(st.max * 1.05).max(1.0);
    let one = |name: &str, v: f32, key: &str| {
        let over = v > limit.pct + 0.5;
        row()
            .key(key.to_string())
            .w_full()
            .h(20.0)
            .gap(view_kit::COL_GAP)
            .center_y()
            .child(
                text(name.to_string())
                    .font(view_kit::BODY)
                    .color(txt())
                    .w(view_kit::LABEL_W),
            )
            .child(bar(
                v / scale,
                if over { warn() } else { c(0x8a93a6) },
                Some(limit.pct / scale),
            ))
            .child(num(text(format!("{v:.0}%"))
                .font(view_kit::NUM)
                .color(if over { warn() } else { txt() })))
    };
    col()
        .w_full()
        .gap(4.0)
        .child(one("Total ink", st.total, "ink-total"))
        .child(one("Max ink", st.max, "ink-max"))
}
