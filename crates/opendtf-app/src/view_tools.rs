//! Image-tool groups of the Adjust panel: Levels, Curves (an interactive
//! curve over the histogram), Replace color, Noise, and the Upscale action
//! (also compact in the item panel). Same look as `view_edit.rs`.

use opendtf_rip::edit::{ColorReplace, Curve, Levels};
use opendtf_rip::histogram::{BINS, Histogram};
use rune::{Color, Cursor, Drag, El, Shape, Tx, canvas_with, col, el, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit};

use crate::State;
use crate::tools::{CHANNELS, Pick, UPSCALE_TARGETS};
use crate::view::{c, muted};
use crate::view_edit::{changed_note, group, hex, pair, swatch, wide_button};
use crate::view_kit::{self, SliderRow};

const CURVE_H: f32 = 210.0;
/// Inset of the curve's 0…1 square inside the graph, so endpoints show whole.
const INSET: f32 = 7.0;
const STRIP_H: f32 = 46.0;

fn well() -> Color {
    c(0x0f1115)
}
fn line() -> Color {
    c(0x262a33)
}

/// The plot color of a channel (0 = RGB).
fn ch_color(ch: usize) -> Color {
    match ch {
        1 => c(0xe0504c),
        2 => c(0x47b462),
        3 => c(0x4a7fe0),
        _ => c(0xe6e8ec),
    }
}

/// The histogram bins under a channel's curve (luminance for RGB).
fn bins_for(h: &Histogram, ch: usize) -> [f32; BINS] {
    match ch {
        1 => h.bins[0],
        2 => h.bins[1],
        3 => h.bins[2],
        _ => h.bins[3],
    }
}

/// A filled histogram across `w × h`, scaled to its 98th-percentile bin.
fn hist_area(sh: Shape, b: &[f32; BINS], w: f32, h: f32, color: Color) -> Shape {
    let mut v: Vec<f32> = b[1..BINS - 1].to_vec();
    v.sort_by(f32::total_cmp);
    let m = v
        .get((v.len() as f32 * 0.98) as usize)
        .copied()
        .unwrap_or(0.0);
    if m <= 0.0 {
        return sh;
    }
    let k = 1.0 / (m * 1.15);
    let dx = w / BINS as f32;
    let mut pts = vec![[0.0, h]];
    for (i, v) in b.iter().enumerate() {
        pts.push([(i as f32 + 0.5) * dx, h - (v * k).clamp(0.0, 1.0) * h]);
    }
    pts.push([w, h]);
    sh.fill(pts, color)
}

fn channel_picker(key: &str, current: usize, on: fn(&mut State, usize)) -> El {
    view_kit::Segmented::new(key, &CHANNELS, Some(current), move |s: &mut State, i| {
        on(s, i)
    })
    .build()
}

// ── curves ────────────────────────────────────────────────────────────

/// The curve editor: click to add a point, drag to move it, drag it off
/// the graph or double-click it to remove it. The histogram of the
/// artwork as loaded sits underneath.
fn curve_graph(s: &State) -> El {
    let ch = s.tools.curve_ch.min(3);
    let curve = s.shown_curve();
    let grabbed = if s.tools.curve_drop {
        None
    } else {
        s.tools.curve_grab
    };
    let hist = s.item().map(|it| bins_for(&it.src_hist, ch));
    // The other channels' curves, faint, so a color cast reads at a glance.
    let others: Vec<(usize, Curve)> = s
        .item()
        .map(|it| {
            (0..4)
                .filter(|&o| o != ch && !it.edits.adjust.curves[o].is_identity())
                .map(|o| (o, it.edits.adjust.curves[o]))
                .collect()
        })
        .unwrap_or_default();
    let plot = canvas_with(move |[w, h], _| {
        let mut sh = Shape::new();
        if let Some(b) = &hist {
            sh = hist_area(sh, b, w, h, c(0x3a3f4a).alpha(0.8));
        }
        for q in 1..4 {
            let f = q as f32 / 4.0;
            sh = sh
                .rect([(w * f).round(), 0.0, 1.0, h], c(0x22262e))
                .rect([0.0, (h * f).round(), w, 1.0], c(0x22262e));
        }
        sh = sh.stroke(
            vec![[INSET, h - INSET], [w - INSET, INSET]],
            1.0,
            c(0x4a505c).alpha(0.6),
        );
        let (m, iw, ih) = (
            INSET,
            (w - 2.0 * INSET).max(1.0),
            (h - 2.0 * INSET).max(1.0),
        );
        let to_px = |x: f32, y: f32| [m + x * iw, m + ih - y * ih];
        for (o, oc) in &others {
            let pts: Vec<[f32; 2]> = oc
                .samples(96)
                .iter()
                .enumerate()
                .map(|(i, &y)| to_px(i as f32 / 95.0, y))
                .collect();
            sh = sh.stroke(pts, 1.0, ch_color(*o).alpha(0.45));
        }
        let pts: Vec<[f32; 2]> = curve
            .samples(160)
            .iter()
            .enumerate()
            .map(|(i, &y)| to_px(i as f32 / 159.0, y))
            .collect();
        sh = sh.stroke(pts, 2.0, ch_color(ch));
        for (i, p) in curve.points().iter().enumerate() {
            let [x, y] = to_px(p[0], p[1]);
            let r = if Some(i) == grabbed { 6.0 } else { 4.5 };
            sh = sh
                .rounded_rect([x - r, y - r, 2.0 * r, 2.0 * r], r, c(0x0f1115))
                .rounded_rect(
                    [x - r + 1.5, y - r + 1.5, 2.0 * r - 3.0, 2.0 * r - 3.0],
                    r - 1.5,
                    if Some(i) == grabbed {
                        c(0x4c8dff)
                    } else {
                        ch_color(ch)
                    },
                );
        }
        sh
    })
    .key("curve-graph")
    .role("img")
    .label("Tone curve: click to add a point, drag to move, drag off or double-click to remove")
    .w_full()
    .h(CURVE_H)
    .cursor(Cursor::Crosshair)
    .on_drag(|s: &mut State, d: &mut Drag, tx: &mut Tx| {
        let u = (d.x - INSET) / (d.w - 2.0 * INSET).max(1.0);
        let v = 1.0 - (d.y - INSET) / (d.h - 2.0 * INSET).max(1.0);
        s.curve_drag(d.phase, u, v, d.clicks);
        tx.instant();
    });
    el().w_full()
        .h(CURVE_H + 2.0)
        .padding(1.0)
        .radius(4.0)
        .fill(well())
        .border(1.0, line())
        .child(plot)
}

pub fn curves_group(s: &State, k: &Kit) -> El {
    let ch = s.tools.curve_ch.min(3);
    let curves = s
        .item()
        .map(|it| it.edits.adjust.curves)
        .unwrap_or_default();
    let n = curves.iter().filter(|c| !c.is_identity()).count();
    let c_now = s.shown_curve();
    let readout = match s
        .tools
        .curve_grab
        .and_then(|i| c_now.points().get(i).copied())
    {
        Some([x, y]) => format!(
            "Input {:.0} → output {:.0}",
            (x * 255.0).round(),
            (y * 255.0).round()
        ),
        None => format!(
            "{} point{}",
            c_now.len(),
            if c_now.len() == 1 { "" } else { "s" }
        ),
    };
    let body = view_kit::rows()
        .child(view_kit::control_row(
            "Channel",
            channel_picker("curve-ch", ch, |s, i| {
                s.tools.curve_ch = i;
                s.tools.curve_grab = None;
            }),
        ))
        .child(curve_graph(s))
        .child(
            row()
                .w_full()
                .min_h(view_kit::ROW_H)
                .center_y()
                .child(view_kit::value(readout).grow(1.0))
                .child(
                    Button::new("Reset curve")
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Small)
                        .disabled(curves[ch].is_identity())
                        .on_press(move |s: &mut State| {
                            s.edit(|e| e.adjust.curves[ch] = Curve::default())
                        })
                        .build(k),
                ),
        );
    group(s, "Curves", changed_note(n), body)
}

// ── levels ────────────────────────────────────────────────────────────

/// The channel's histogram with the input black, gamma and white markers.
fn levels_strip(s: &State, l: Levels, ch: usize) -> El {
    let hist = s.item().map(|it| bins_for(&it.src_hist, ch));
    let plot = canvas_with(move |[w, h], _| {
        let mut sh = Shape::new();
        if let Some(b) = &hist {
            sh = hist_area(sh, b, w, h - 8.0, c(0x5a606c));
        }
        let lo = l.in_black.clamp(0.0, 254.0) / 255.0;
        let hi = (l.in_white.clamp(1.0, 255.0) / 255.0).max(lo + 1.0 / 255.0);
        // Where the output reaches 50 %: lo + (hi − lo) · 0.5^gamma.
        let mid = lo + (hi - lo) * 0.5f32.powf(l.gamma.clamp(0.1, 10.0));
        let tri = |sh: Shape, x: f32, col: Color| {
            let x = x * w;
            sh.fill(vec![[x, h - 8.0], [x - 5.0, h], [x + 5.0, h]], col)
        };
        sh = sh
            .rect([0.0, 0.0, lo * w, h - 8.0], c(0x000000).alpha(0.45))
            .rect([hi * w, 0.0, w - hi * w, h - 8.0], c(0x000000).alpha(0.45));
        sh = tri(sh, lo, c(0xe6e8ec));
        sh = sh.fill(
            vec![
                [lo * w, h - 6.0],
                [lo * w - 3.5, h - 0.5],
                [lo * w + 3.5, h - 0.5],
            ],
            c(0x101216),
        );
        sh = tri(sh, mid, c(0x8a92a0));
        tri(sh, hi, c(0xf2f3f5))
    })
    .key("levels-strip")
    .w_full()
    .h(STRIP_H);
    el().w_full()
        .h(STRIP_H + 2.0)
        .padding(1.0)
        .radius(4.0)
        .fill(well())
        .border(1.0, line())
        .child(plot)
}

type LevelGet = fn(&Levels) -> f32;
type LevelSet = fn(&mut Levels, f32);

const LEVEL_SLIDERS: [(&str, f32, f32, f32, LevelGet, LevelSet); 5] = [
    (
        "Input black",
        0.0,
        254.0,
        1.0,
        |l| l.in_black,
        |l, v| l.in_black = v,
    ),
    (
        "Input white",
        1.0,
        255.0,
        1.0,
        |l| l.in_white,
        |l, v| l.in_white = v,
    ),
    ("Gamma", 0.1, 5.0, 0.01, |l| l.gamma, |l, v| l.gamma = v),
    (
        "Output black",
        0.0,
        255.0,
        1.0,
        |l| l.out_black,
        |l, v| l.out_black = v,
    ),
    (
        "Output white",
        0.0,
        255.0,
        1.0,
        |l| l.out_white,
        |l, v| l.out_white = v,
    ),
];

pub fn levels_group(s: &State, k: &Kit) -> El {
    let ch = s.tools.levels_ch.min(3);
    // Old edit stacks keep their black / white points in the legacy fields.
    let a = s
        .item()
        .map(|it| it.edits.adjust.migrated())
        .unwrap_or_default();
    let l = a.levels[ch];
    let n = a.levels.iter().filter(|l| !l.is_identity()).count();
    let mut body = view_kit::rows()
        .child(view_kit::control_row(
            "Channel",
            channel_picker("levels-ch", ch, |s, i| s.tools.levels_ch = i),
        ))
        .child(levels_strip(s, l, ch));
    for (name, lo, hi, step, get, put) in LEVEL_SLIDERS {
        let v = get(&l);
        body = body.child(
            SliderRow::new(
                format!("lv-{name}"),
                name,
                v,
                lo..=hi,
                move |s: &mut State, v, done| {
                    s.edit_live(done, |e| {
                        e.adjust.migrate_legacy();
                        put(&mut e.adjust.levels[ch], v);
                    })
                },
            )
            .step(step)
            .shown(if step < 1.0 {
                format!("{v:.2}")
            } else {
                format!("{v:.0}")
            })
            .default(get(&Levels::default()))
            .build(s, k),
        );
    }
    body = body.child(
        row().w_full().justify_end().child(
            Button::new(format!("Reset {} levels", CHANNELS[ch]))
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .disabled(l.is_identity())
                .on_press(move |s: &mut State| {
                    s.edit(|e| {
                        e.adjust.migrate_legacy();
                        e.adjust.levels[ch] = Levels::default();
                    })
                })
                .build(k),
        ),
    );
    group(s, "Levels", changed_note(n), body)
}

// ── replace color ─────────────────────────────────────────────────────

fn color_chip(rgb: Option<[u8; 3]>, name: &str, sub: String) -> El {
    let sw = match rgb {
        Some(c) => swatch(c, 24.0),
        None => el()
            .size(24.0, 24.0)
            .radius(4.0)
            .border(1.0, c(0x4a505c))
            .fill(c(0x17191e)),
    };
    row()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .gap(8.0)
        .center_y()
        .child(sw)
        .child(
            col()
                .shrink()
                .min_w(0.0)
                .gap(1.0)
                .child(view_kit::label(name.to_string()))
                .child(view_kit::value(sub).max_lines(1)),
        )
}

pub fn replace_group(s: &State, k: &Kit, layer: &mut Vec<El>) -> El {
    let r = s.item().and_then(|it| it.edits.color_replace);
    let pick = s.tools.pick;
    let has = s.item().is_some();
    let pick_btn = |t: &str, p: Pick| {
        Button::new(if pick == p {
            "Click the artwork…".to_string()
        } else {
            t.to_string()
        })
        .variant(if pick == p {
            ButtonVariant::Contrast
        } else {
            ButtonVariant::Outline
        })
        .control_size(ControlSize::Small)
        .disabled(!has)
        .help("Then click the artwork to sample a color".to_string())
        .on_press(move |s: &mut State| s.toggle_pick(p))
        .build(k)
    };
    let Some(r) = r else {
        let body = view_kit::rows().child(wide_button(pick_btn(
            "Pick color to replace",
            Pick::ReplaceFrom,
        )));
        return group(s, "Replace color", None, body);
    };
    let swatches = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(crate::colorpick::color_well(
            s,
            k,
            layer,
            crate::colorpick::ColorTarget::ReplaceTo,
            24.0,
        ))
        .child(
            text(match r.to {
                Some(t) => hex(t),
                None => "No target color".to_string(),
            })
            .color(muted()),
        );
    let shift_only = Button::new("Shift only")
        .variant(if r.to.is_none() {
            ButtonVariant::Contrast
        } else {
            ButtonVariant::Ghost
        })
        .control_size(ControlSize::Small)
        .help("No target color: only the hue, saturation and lightness shifts".to_string())
        .on_press(|s: &mut State| {
            s.edit(|e| {
                if let Some(r) = &mut e.color_replace {
                    r.to = None;
                }
            })
        })
        .build(k);
    type RGet = fn(&ColorReplace) -> f32;
    type RSet = fn(&mut ColorReplace, f32);
    let sliders: [(&str, f32, f32, &'static str, RGet, RSet); 4] = [
        ("Fuzziness", 0.0, 100.0, "", |r| r.fuzz, |r, v| r.fuzz = v),
        ("Hue", -180.0, 180.0, "°", |r| r.hue, |r, v| r.hue = v),
        (
            "Saturation",
            -100.0,
            100.0,
            "",
            |r| r.saturation,
            |r, v| r.saturation = v,
        ),
        (
            "Lightness",
            -100.0,
            100.0,
            "",
            |r| r.lightness,
            |r, v| r.lightness = v,
        ),
    ];
    let mut body = view_kit::rows()
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(color_chip(Some(r.from), "Replace", hex(r.from)))
                .child(view_kit::label("→"))
                .child(color_chip(
                    r.to,
                    "With",
                    r.to.map(hex).unwrap_or_else(|| "shift only".into()),
                )),
        )
        .child(pair(
            pick_btn("Pick source", Pick::ReplaceFrom),
            pick_btn("Pick target", Pick::ReplaceTo),
        ))
        .child(swatches)
        .child(
            row()
                .w_full()
                .child(shift_only)
                .child(el().grow(1.0))
                .child(
                    Button::new("Remove")
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut State| s.edit(|e| e.color_replace = None))
                        .build(k),
                ),
        );
    let d = ColorReplace::default();
    for (name, lo, hi, unit, get, put) in sliders {
        let v = get(&r);
        let mut row_ = SliderRow::new(
            format!("rp-{name}"),
            name,
            v,
            lo..=hi,
            move |s: &mut State, v, done| s.edit_replace(done, |r| put(r, v)),
        )
        .step(1.0)
        .unit(unit)
        .default(get(&d));
        if lo < 0.0 {
            row_ = row_.bipolar();
        }
        body = body.child(row_.build(s, k));
    }
    group(s, "Replace color", Some("on".into()), body)
}

// ── noise ─────────────────────────────────────────────────────────────

pub fn denoise_body(s: &State, k: &Kit) -> (El, usize) {
    let d = s.item().and_then(|it| it.edits.denoise);
    let mut body = view_kit::rows().child(view_kit::switch_row(
        k,
        "denoise",
        "Reduce noise",
        Some("Edges stay sharp"),
        d.is_some(),
        |s: &mut State| s.toggle_denoise(),
    ));
    if let Some(d) = d {
        let dd = opendtf_rip::filters::Denoise::default();
        body = body
            .child(
                SliderRow::new(
                    "dn-strength",
                    "Strength",
                    d.strength,
                    0.0..=100.0,
                    |s: &mut State, v, done| {
                        s.edit_live(done, |e| {
                            if let Some(d) = &mut e.denoise {
                                d.strength = v
                            }
                        })
                    },
                )
                .step(1.0)
                .default(dd.strength)
                .build(s, k),
            )
            .child(
                SliderRow::new(
                    "dn-radius",
                    "Radius",
                    d.radius,
                    1.0..=8.0,
                    |s: &mut State, v, done| {
                        s.edit_live(done, |e| {
                            if let Some(d) = &mut e.denoise {
                                d.radius = v
                            }
                        })
                    },
                )
                .step(0.5)
                .unit("px")
                .default(dd.radius)
                .build(s, k),
            );
    }
    (body, d.is_some() as usize)
}

// ── upscale ───────────────────────────────────────────────────────────

const UPSCALE_STEPS: [&str; 6] = ["Off", "2×", "3×", "4×", "360", "720"];

/// The step shown as chosen: `None` for a factor no step makes (an older
/// project's "300" keeps its factor and shows none).
fn upscale_index(u: Option<opendtf_rip::filters::Upscale>) -> Option<usize> {
    match u {
        None => Some(0),
        Some(u) => match (u.target_ppi, u.factor) {
            (Some(360), _) => Some(4),
            (Some(720), _) => Some(5),
            (None, 2.0) => Some(1),
            (None, 3.0) => Some(2),
            (None, 4.0) => Some(3),
            _ => None,
        },
    }
}

fn upscale_picker(s: &State) -> El {
    let u = s.item().and_then(|it| it.edits.upscale);
    view_kit::Segmented::new(
        "upscale",
        &UPSCALE_STEPS,
        upscale_index(u),
        |s: &mut State, i| match i {
            0 => s.set_upscale(1.0),
            1..=3 => s.set_upscale(i as f32 + 1.0),
            4 => s.upscale_to_target(UPSCALE_TARGETS[0]),
            _ => s.upscale_to_target(UPSCALE_TARGETS[1]),
        },
    )
    .help(
        4,
        "Upscale to 360 ppi at the current size: an even fit on the print grid".to_string(),
    )
    .help(
        5,
        "Upscale to 720 ppi: one pixel per dot across".to_string(),
    )
    .build()
}

/// "150 ppi → 360 ppi (2.40×) · even on the print grid" (or just the art's
/// resolution without an upscale), under the Upscale row; amber while too
/// low to print well. "ppi" is the art's; "dpi" stays the printer's.
fn dpi_line(s: &State) -> Option<El> {
    let it = s.item()?;
    let base = s.base_dpi()?;
    let f = it.edits.upscale_factor();
    let low = base < 150.0;
    let to = base * f;
    let grid = if (to - 360.0).abs() < 2.0 {
        " · even on the print grid"
    } else if (to - 720.0).abs() < 2.0 {
        " · one pixel per dot across"
    } else {
        ""
    };
    let t = if f > 1.0 {
        format!("{base:.0} ppi → {to:.0} ppi ({f:.2}×){grid}")
    } else if low {
        format!("{base:.0} ppi: below 150, upscale for print")
    } else {
        format!("{base:.0} ppi")
    };
    Some(
        row()
            .w_full()
            .child(el().w(view_kit::LABEL_W + view_kit::COL_GAP))
            .child(
                rune::text(t)
                    .font(view_kit::CAPTION)
                    .color(if low && f <= 1.0 {
                        view_kit::warn_col()
                    } else {
                        muted()
                    })
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0)
                    .wrap()
                    .key("upscale-dpi"),
            ),
    )
}

/// Method: how new pixels are made (upscale and print step); Automatic
/// says what it picked.
fn method_row(s: &State, k: &Kit, layer: &mut Vec<El>, key: &'static str) -> El {
    use opendtf_rip::resample::Method;
    let Some(it) = s.item() else {
        return el();
    };
    let cur = Method::ALL
        .iter()
        .position(|m| *m == it.edits.method)
        .unwrap_or(0);
    let opts: Vec<view_kit::Opt> = Method::ALL
        .iter()
        .map(|m| {
            let name = if *m == Method::Automatic && *m == it.edits.method {
                format!("Automatic · {}", it.method().name())
            } else {
                m.name().to_string()
            };
            view_kit::Opt::new(name, Some(m.hint()))
        })
        .collect();
    view_kit::select_row(
        s,
        k,
        layer,
        key,
        "Method",
        &opts,
        cur,
        |s: &mut State, i, _| s.set_method(Method::ALL[i]),
    )
}

/// Reduce noise, for Preserve details with an upscale on.
fn reduce_noise_row(s: &State, k: &Kit) -> Option<El> {
    let it = s.item()?;
    let u = it.edits.upscale.filter(|u| u.factor > 1.0)?;
    (it.method() == opendtf_rip::resample::Method::PreserveDetails).then(|| {
        SliderRow::new(
            "up-noise",
            "Reduce noise",
            u.reduce_noise,
            0.0..=100.0,
            |s: &mut State, v, done| s.edit_upscale(done, |u| u.reduce_noise = v),
        )
        .step(5.0)
        .unit("%")
        .help("Cleans JPEG blocks and grain before enlarging")
        .build(s, k)
    })
}

/// The item panel's Upscale row (select tool).
pub fn upscale_compact(s: &State, k: &Kit, layer: &mut Vec<El>) -> El {
    let Some(it) = s.item() else {
        return el();
    };
    if it.vector.is_some() {
        return view_kit::info_row("Upscale", "Vector · sharp at any size").key("upscale-vector");
    }
    view_kit::rows()
        .key("upscale-row")
        .gap(4.0)
        .child(view_kit::control_row("Upscale", upscale_picker(s)))
        .children(dpi_line(s))
        .child(method_row(s, k, layer, "method-layout"))
        .children(reduce_noise_row(s, k))
}

/// The Adjust panel's Resolution group: the upscale with its options.
pub fn upscale_group(s: &State, k: &Kit, layer: &mut Vec<El>) -> El {
    let Some(it) = s.item() else {
        return el();
    };
    if it.vector.is_some() {
        let kind = match it.vector.as_ref().map(|v| v.kind) {
            Some(opendtf_rip::vector::VectorKind::Pdf) => "PDF",
            _ => "SVG",
        };
        let body = view_kit::info_row("Vector", format!("{kind} · always sharp")).help(format!(
            "Re-rasterized at {:.0} ppi whenever it's resized, so it stays sharp.",
            opendtf_rip::vector::VECTOR_DPI
        ));
        return group(s, "Resolution", Some("vector".into()), body);
    }
    let u = it.edits.upscale;
    let mut body = view_kit::rows()
        .child(view_kit::control_row("Upscale", upscale_picker(s)))
        .children(dpi_line(s))
        .child(method_row(s, k, layer, "method-adjust"))
        .children(reduce_noise_row(s, k));
    // Preserve details' finer options (today's upscaler).
    if let Some(u) = u.filter(|_| it.method() == opendtf_rip::resample::Method::PreserveDetails) {
        body = body
            .child(view_kit::switch_row(
                k,
                "up-smooth",
                "Smooth jagged edges",
                None,
                u.smooth,
                |s: &mut State| s.edit_upscale(true, |u| u.smooth = !u.smooth),
            ))
            .child(
                SliderRow::new(
                    "up-sharpen",
                    "Sharpen",
                    u.sharpen,
                    0.0..=150.0,
                    |s: &mut State, v, done| s.edit_upscale(done, |u| u.sharpen = v),
                )
                .step(5.0)
                .unit("%")
                .build(s, k),
            );
    }

    group(
        s,
        "Resolution",
        u.map(|u| format!("{:.2}×", u.factor)),
        body,
    )
}
