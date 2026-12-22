//! The Halftone tool's panel: one "Halftone & knockout" group, top to
//! bottom Shirt → Look → Screen → Tone → Check, with Print LPI test sheet…
//! and Remove in its footer; plus the pink "Highlight dropped areas"
//! overlay on the sheet. State and logic: `look.rs` (shirt, look, shared
//! screen) and `knockout_ui.rs` (how much drops out, the highlight).
//! Colors are dark-palette tokens through [`c`] (both themes, `theme.rs`).

use opendtf_rip::art_halftone::FadeCurve;
use opendtf_rip::knockout;
use rune::{
    Color, Cursor, Drag, El, Icon, Shape, SurfaceFit, TextStyle, Tx, canvas_with, col, el, icon,
    row, text,
};
use rune_kit::{ControlSize, Kit, NumberField, NumberFieldState, Switch};

use crate::colorpick::{ColorTarget, color_well, to_hex};
use crate::knockout_ui::Preset;
use crate::look::{Look, SHIRTS, shirt_caption};
use crate::tools::Pick;
use crate::view::{QUICK_TIP, c, muted, txt};
use crate::view_edit::rgb_color;
use crate::view_kit::{self, SliderRow};
use crate::{FM, SHAPES, State, icons};

/// The group's name (its fold state).
pub const NAME: &str = "Halftone & knockout";
/// Width of the panel's content.
const W: f32 = view_kit::INNER;
/// The ramp: bar height, handle overhang above and below.
const RAMP_H: f32 = 28.0;
const OVER: f32 = 6.0;
/// The fade curve's graph height.
const CURVE_H: f32 = 112.0;

const STRONG: TextStyle = TextStyle::new(12.0, 600.0);
const LEAD: TextStyle = TextStyle::new(13.0, 600.0);

fn secondary() -> Color {
    c(0xc9cdd4)
}
fn link() -> Color {
    c(0x5aa9ff)
}
fn raised() -> Color {
    c(0x1d2027)
}
fn card_line() -> Color {
    c(0x2c313b)
}
fn outline() -> Color {
    c(0x3a404c)
}
fn accent() -> Color {
    c(0x4c8dff)
}
fn picked_fill() -> Color {
    c(0x23304a)
}
fn info_fill() -> Color {
    c(0x1b1f27)
}
fn on_green() -> Color {
    c(0x3ecf8e)
}

/// The panel (the Halftone tool's groups).
pub fn halftone_panel(s: &State, k: &Kit, layer: &mut Vec<El>) -> Vec<El> {
    vec![group(s, k, layer)]
}

fn group(s: &State, k: &Kit, layer: &mut Vec<El>) -> El {
    let look = s.look();
    let open = !s.folded.contains(&NAME);
    let status = if s.item().is_none() || look == Look::Solid {
        "Off".to_string()
    } else {
        look.name().to_string()
    };
    let head = view_kit::header_tinted(
        format!("grp-{NAME}"),
        NAME,
        open,
        Some(status),
        if look == Look::Solid {
            muted()
        } else {
            on_green()
        },
        |s: &mut State| s.toggle_group(NAME),
    );
    let mut sec = col()
        .key("ht-group")
        .w_full()
        .border_sides([0.0, 0.0, 1.0, 0.0], view_kit::line())
        .child(head);
    if !open {
        return sec;
    }
    let body = if s.item().is_none() {
        col().w_full().pt(4.0).child(empty_state())
    } else {
        let mut b = col()
            .w_full()
            .gap(view_kit::ROW_GAP)
            .child(shirt_section(s, k, layer))
            .child(look_section(s, k));
        if look != Look::Solid {
            b = b.child(screen_section(s, k)).child(tone_section(s, k));
        }
        b.child(check_section(s, k, look))
    };
    sec = sec.child(col().w_full().px(view_kit::PAD).pb(12.0).child(body));
    sec.child(footer(s, look))
}

/// Print LPI test sheet… and Remove.
fn footer(s: &State, look: Look) -> El {
    row()
        .key("ht-footer")
        .w_full()
        .px(view_kit::PAD)
        .py(10.0)
        .gap(8.0)
        .center_y()
        .border_sides([1.0, 0.0, 0.0, 0.0], view_kit::line())
        .child(
            button(
                "ht-lpi-test",
                "Print LPI test sheet…",
                Some(&icons::PRINT),
                Look_::Neutral,
                "Print a strip of 15–65 lpi patches to find the finest screen your film and press hold",
                true,
                State::open_lpi_test,
            )
            .grow(1.0)
            .shrink()
            .min_w(0.0),
        )
        .child(button(
            "ht-remove",
            "Remove",
            Some(&icons::TRASH),
            Look_::Danger,
            "Remove the halftone and the knockout (undo brings them back)",
            s.item().is_some() && look != Look::Solid,
            State::remove_look,
        ))
}

// ── 1. shirt ──────────────────────────────────────────────────────────

fn shirt_section(s: &State, k: &Kit, layer: &mut Vec<El>) -> El {
    let shirt = s.shirt();
    let armed = s.tools.pick == Pick::Garment;
    let mut swatches = row()
        .key("ht-shirt")
        .role("radiogroup")
        .label("Shirt")
        .w_full()
        .gap(7.0)
        .center_y();
    for (i, (name, rgb)) in SHIRTS.iter().copied().enumerate() {
        let on = shirt == rgb;
        swatches = swatches.child(shirt_swatch(
            format!("ht-shirt-{i}"),
            rgb,
            on,
            format!(
                "{name}{}",
                if rgb.is_none() {
                    ": no shirt, the film look"
                } else {
                    " shirt"
                }
            ),
            move |s: &mut State| s.set_shirt(rgb),
        ));
    }
    // A picked color of its own (not one of the swatches).
    if let Some(g) = shirt.filter(|g| SHIRTS.iter().all(|(_, c)| *c != Some(*g))) {
        swatches = swatches.child(shirt_swatch(
            "ht-shirt-custom".to_string(),
            Some(g),
            true,
            format!("Shirt {}", to_hex(g)),
            move |s: &mut State| s.set_shirt(Some(g)),
        ));
    }
    swatches = swatches
        .child(el().grow(1.0))
        .child(square(
            "ht-dropper",
            &icons::DROPPER,
            armed,
            if armed {
                "Click the shirt color on the sheet (Esc stops)"
            } else {
                "Pick the shirt color from the sheet"
            },
            |s: &mut State| s.toggle_pick(Pick::Garment),
        ))
        .child(color_well(s, k, layer, ColorTarget::Knockout, 26.0));
    let caption = if armed {
        "The eyedropper is on: click the shirt color in a design. Esc stops.".to_string()
    } else {
        shirt_caption(shirt)
    };
    col()
        .w_full()
        .gap(view_kit::ROW_GAP)
        .child(view_kit::group_label("Shirt"))
        .child(swatches)
        .child(
            text(caption)
                .font(view_kit::CAPTION)
                .color(if armed { c(0xb4d0ff) } else { muted() })
                .w_full()
                .wrap()
                .key("ht-shirt-caption"),
        )
}

/// A round shirt swatch (`None`: film, drawn as clear with a slash).
fn shirt_swatch(
    key: String,
    rgb: Option<[u8; 3]>,
    on: bool,
    label: String,
    f: impl Fn(&mut State) + 'static,
) -> El {
    let d = 24.0;
    let inner = match rgb {
        Some(rgb) => el()
            .size(d, d)
            .radius(d / 2.0)
            .fill(rgb_color(rgb))
            .border(1.0, c(0x4a505c)),
        None => canvas_with(move |[w, h], _| {
            let mut sh = Shape::new();
            let r = w.min(h) / 2.0;
            let (cx, cy) = (w / 2.0, h / 2.0);
            let a = std::f32::consts::FRAC_1_SQRT_2 * (r - 2.0);
            sh = sh.stroke(vec![[cx - a, cy + a], [cx + a, cy - a]], 1.6, c(0xe05a5a));
            sh
        })
        .size(d, d)
        .radius(d / 2.0)
        .fill(c(0x2a2d34))
        .border(1.0, c(0x4a505c)),
    };
    press(
        row()
            .size(d + 6.0, d + 6.0)
            .radius((d + 6.0) / 2.0)
            .center()
            .border(2.0, if on { accent() } else { c(0x000000).alpha(0.0) })
            .hover(c(0x23272f)),
        key,
        label.clone(),
    )
    .role("radio")
    .a11y_selected(on)
    .help(label)
    .child(inner)
    .on_press(f)
}

// ── 2. look ───────────────────────────────────────────────────────────

fn look_section(s: &State, _k: &Kit) -> El {
    let look = s.look();
    let shirt = s.shirt().is_some();
    let names: Vec<&str> = Look::ALL.iter().map(|l| l.name()).collect();
    let mut seg = view_kit::Segmented::new(
        "ht-look",
        &names,
        Look::ALL.iter().position(|l| *l == look),
        |s: &mut State, i| s.set_look(Look::ALL[i.min(3)]),
    );
    for (i, l) in Look::ALL.iter().enumerate() {
        let help = if l.knockout() && !shirt {
            "Pick a shirt first: Knockout drops its color".to_string()
        } else {
            l.caption().to_string()
        };
        seg = seg.help(i, help).disabled(i, l.knockout() && !shirt);
    }
    let mut c_ = col()
        .w_full()
        .gap(view_kit::ROW_GAP)
        .child(view_kit::group_label("Look"))
        .child(seg.build())
        .child(view_kit::note(look.caption()).key("ht-look-caption"));
    if look.halftone() {
        let h = s.halftone_shown();
        c_ = c_.child(view_kit::segmented_row(
            "Between dots",
            view_kit::Segmented::new(
                "ht-between",
                &["Shirt shows", "White"],
                Some(usize::from(!h.knockout)),
                |s: &mut State, i| s.halftone_live(true, |h| h.knockout = i == 0),
            )
            .help(
                0,
                "Clear between the dots: the shirt shows through (no ink, no white)",
            )
            .help(1, "White ink between the dots, a paper-like look"),
        ));
    }
    c_
}

// ── 3. screen ─────────────────────────────────────────────────────────

/// The shapes' icons, in [`SHAPES`] order.
const SHAPE_ICONS: [&Icon; 8] = [
    &icons::PAT_DOTS,
    &icons::PAT_ELLIPSE,
    &icons::PAT_DIAMOND,
    &icons::PAT_SQUARE,
    &icons::PAT_LINES,
    &icons::PAT_CROSS,
    &icons::PAT_GRID,
    &icons::PAT_FM,
];

const SHAPE_HELP: [&str; 8] = [
    "Round dots: the classic halftone",
    "Elliptical dots: they join into chains in the midtones, smoother midtones",
    "Diamond dots: they meet corner to corner at 50 %, crisp checkerboard midtones",
    "Square dots",
    "A line screen",
    "Crosses that join into a grid in the darks",
    "A grid of lines with square holes",
    "FM: fine scattered dots instead of a regular screen (no frequency or angle)",
];

fn screen_section(s: &State, k: &Kit) -> El {
    let look = s.look();
    let h = s.halftone_shown();
    let mut tiles = col()
        .key("ht-shape")
        .role("radiogroup")
        .label("Dot shape")
        .w_full()
        .gap(6.0);
    for r in 0..2 {
        let mut line = row().w_full().gap(6.0);
        for i in r * 4..r * 4 + 4 {
            let on = h.pattern == i;
            line = line.child(
                press(
                    col()
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .pt(7.0)
                        .pb(5.0)
                        .gap(3.0)
                        .center()
                        .radius(8.0)
                        .fill(if on { picked_fill() } else { raised() })
                        .border(
                            if on { 2.0 } else { 1.0 },
                            if on { accent() } else { card_line() },
                        )
                        .hover_fill(if on { picked_fill() } else { c(0x23272f) }),
                    format!("ht-shape-{i}"),
                    SHAPES[i],
                )
                .role("radio")
                .a11y_selected(on)
                .help(SHAPE_HELP[i].to_string())
                .child(icon(SHAPE_ICONS[i], 20.0).color(if on { txt() } else { secondary() }))
                .child(
                    text(SHAPES[i])
                        .font(if on { STRONG } else { view_kit::BODY })
                        .color(if on { txt() } else { secondary() }),
                )
                .on_press(move |s: &mut State| s.halftone_live(true, |h| h.pattern = i)),
            );
        }
        tiles = tiles.child(line);
    }
    let mut c_ = col()
        .w_full()
        .gap(view_kit::ROW_GAP)
        .child(view_kit::group_label("Screen"))
        .child(tiles);
    if h.pattern == FM {
        c_ = c_.child(view_kit::note(
            "FM scatters fine dots instead of a regular screen: no frequency or angle.",
        ));
    } else {
        c_ = c_
            .child(
                SliderRow::new(
                    "lpi",
                    "Frequency",
                    h.lpi,
                    15.0..=65.0,
                    |s: &mut State, v, done| s.halftone_live(done, |h| h.lpi = v),
                )
                .step(1.0)
                .unit("lpi")
                .default(knockout::DEFAULT_LPI)
                .help("Lines per inch, for the halftone and the knockout's fade alike")
                .build(s, k),
            )
            .children(s.finer_than_tested().map(|held| {
                row()
                    .key("ht-lpi-warn")
                    .w_full()
                    .child(el().w(view_kit::LABEL_W + view_kit::COL_GAP))
                    .child(
                        row()
                            .gap(5.0)
                            .center_y()
                            .child(icon(&icons::WARN, 12.0).color(view_kit::warn_col()))
                            .child(
                                text(format!("Finer than your tested {held:.0} lpi"))
                                    .font(view_kit::CAPTION)
                                    .color(view_kit::warn_col()),
                            ),
                    )
                    .help(
                        "The LPI test sheet held up to this on your film and press: finer dots may not hold"
                            .to_string(),
                    )
            }))
            .child(
                SliderRow::new(
                    "angle",
                    "Angle",
                    h.angle,
                    0.0..=90.0,
                    |s: &mut State, v, done| s.halftone_live(done, |h| h.angle = v),
                )
                .step(0.5)
                .unit("°")
                .default(knockout::DEFAULT_ANGLE)
                .help("Off the horizontal, so dot rows don't line up with the print passes")
                .build(s, k),
            );
    }
    if look.halftone() {
        let auto = s.dots_auto();
        c_ = c_.child(view_kit::segmented_row(
            "Dots from",
            view_kit::Segmented::new(
                "ht-from",
                &["Dark areas", "Light areas"],
                Some(h.from_light as usize),
                |s: &mut State, i| s.set_dots_from(i == 1),
            )
            .help(
                0,
                "Big dots where the art is dark: for white and light shirts",
            )
            .help(
                1,
                "Big dots where the art is light: for dark shirts, so the shirt fills the shadows",
            ),
        ));
        c_ = c_.child(view_kit::row_note(if auto {
            "Auto: follows the shirt"
        } else {
            "Set by hand"
        }));
    }
    c_
}

// ── 4. tone ───────────────────────────────────────────────────────────

fn tone_section(s: &State, k: &Kit) -> El {
    let mut c_ = col()
        .w_full()
        .gap(view_kit::ROW_GAP)
        .child(view_kit::group_label("Tone"));
    if let Some(ko) = s.item().and_then(|it| it.edits.knockout) {
        let preset = Preset::of(&ko);
        let mut seg = view_kit::Segmented::new(
            "ko-preset",
            &["Subtle", "Balanced", "Strong"],
            preset.map(|p| Preset::ALL.iter().position(|q| *q == p).unwrap_or(1)),
            |s: &mut State, i| s.ko_preset(Preset::ALL[i.min(2)]),
        );
        for (i, p) in Preset::ALL.iter().enumerate() {
            seg = seg.help(i, p.help());
        }
        c_ = c_
            .child(view_kit::segmented_row("Drops out", seg))
            .child(ramp(s, k, ko));
    }
    c_.child(curve_row(s)).children(
        s.ko.curve_open
            .then(|| curve_editor(s, k, s.halftone_shown().curve)),
    )
}

/// "Gamma 1.25 · black point 6% · white point 96%" (or "Linear").
pub fn curve_summary(cv: &FadeCurve) -> String {
    if cv.is_linear() {
        return "Linear".to_string();
    }
    format!(
        "Gamma {:.2} · black point {:.0}% · white point {:.0}%",
        cv.gamma,
        cv.black * 100.0,
        cv.white * 100.0
    )
}

/// The Fade curve row: Edit, and the summary under it (double-click the
/// label: Linear).
fn curve_row(s: &State) -> El {
    let cv = s.halftone_shown().curve;
    let open = s.ko.curve_open;
    let head = row()
        .key("ht-curve-row")
        .w_full()
        .min_h(view_kit::ROW_H)
        .gap(view_kit::COL_GAP)
        .center_y()
        .child(
            row()
                .key("ht-curve-label")
                .grow(1.0)
                .h(view_kit::ROW_H)
                .center_y()
                .help(
                    "How tone becomes dot size before screening · double-click for Linear"
                        .to_string(),
                )
                .on_double_press(|s: &mut State| s.set_curve_preset(1))
                .child(text("Fade curve").font(view_kit::BODY).color(muted())),
        )
        .child(
            press(
                row()
                    .px(10.0)
                    .h(24.0)
                    .radius(5.0)
                    .center()
                    .fill(c(0x262b35))
                    .hover_fill(c(0x2f3540)),
                "ht-curve-edit",
                if open { "Done" } else { "Edit" },
            )
            .a11y_selected(open)
            .help(
                if open {
                    "Close the curve"
                } else {
                    "Edit the fade curve"
                }
                .to_string(),
            )
            .child(
                text(if open { "Done" } else { "Edit" })
                    .font(view_kit::BODY)
                    .color(secondary()),
            )
            .on_press(|s: &mut State| s.ko.curve_open = !s.ko.curve_open),
        );
    col().w_full().gap(2.0).child(head).child(
        text(curve_summary(&cv))
            .font(view_kit::CAPTION)
            .color(txt())
            .w_full()
            .wrap()
            .key("ht-curve-summary"),
    )
}

/// The curve editor: the graph, presets and the three values.
fn curve_editor(s: &State, k: &Kit, cv: FadeCurve) -> El {
    let graph = canvas_with(move |[w, h], _| {
        let mut sh = Shape::new();
        let m = 6.0;
        let (iw, ih) = ((w - 2.0 * m).max(1.0), (h - 2.0 * m).max(1.0));
        let to_px = |x: f32, y: f32| [m + x * iw, m + ih - y * ih];
        for q in 1..4 {
            let f = q as f32 / 4.0;
            sh = sh
                .rect([(m + iw * f).round(), m, 1.0, ih], c(0x22262e))
                .rect([m, (m + ih * f).round(), iw, 1.0], c(0x22262e));
        }
        // Linear, for reference.
        sh = sh.stroke(
            vec![to_px(0.0, 0.0), to_px(1.0, 1.0)],
            1.0,
            c(0x4a505c).alpha(0.6),
        );
        // No dot below the black point, solid above the white point.
        let (b, wp) = (cv.black.clamp(0.0, 1.0), cv.white.clamp(0.0, 1.0));
        if b > 0.0 {
            let [x0, _] = to_px(0.0, 0.0);
            let [x1, _] = to_px(b, 0.0);
            sh = sh.rect([x0, m, x1 - x0, ih], c(0x000000).alpha(0.25));
        }
        if wp < 1.0 {
            let [x0, _] = to_px(wp, 0.0);
            let [x1, _] = to_px(1.0, 0.0);
            sh = sh.rect([x0, m, x1 - x0, ih], c(0x4c8dff).alpha(0.10));
        }
        let pts: Vec<[f32; 2]> = (0..=128)
            .map(|i| {
                let x = i as f32 / 128.0;
                to_px(x, cv.apply(x))
            })
            .collect();
        sh = sh.stroke(pts, 2.0, c(0x4c8dff));
        for (x, y) in [(b, 0.0), (wp, 1.0)] {
            let [px, py] = to_px(x, y);
            sh = sh
                .rounded_rect([px - 4.5, py - 4.5, 9.0, 9.0], 4.5, c(0x0f1115))
                .rounded_rect([px - 3.0, py - 3.0, 6.0, 6.0], 3.0, c(0xd9dce1));
        }
        sh
    })
    .key("ht-curve-graph")
    .role("img")
    .label(format!("Fade curve: {}", curve_summary(&cv)))
    .help(
        "Artwork tone (across) → dot size (up), before screening · double-click for Linear"
            .to_string(),
    )
    .on_double_press(|s: &mut State| s.set_curve_preset(1))
    .w_full()
    .h(CURVE_H);
    let graph = el()
        .w_full()
        .h(CURVE_H + 2.0)
        .padding(1.0)
        .radius(4.0)
        .fill(c(0x121419))
        .border(1.0, view_kit::line())
        .child(graph);
    let names: Vec<&str> = FadeCurve::PRESETS.iter().map(|p| p.0).collect();
    let mut presets = view_kit::Segmented::new(
        "ht-curve-preset",
        &names,
        cv.preset(),
        |s: &mut State, i| s.set_curve_preset(i),
    );
    for (i, help) in [
        "Smaller mid dots; the lightest tones drop, the near-solid close up",
        "Tone in = dot size out",
        "Bigger mid dots and an early solid: bolder",
        "A worn, open look: light tones drop out, small mid dots",
    ]
    .into_iter()
    .enumerate()
    {
        presets = presets.help(i, help);
    }
    let d = FadeCurve::LINEAR;
    col()
        .key("ht-curve-editor")
        .w_full()
        .gap(view_kit::ROW_GAP)
        .child(graph)
        .child(presets.build())
        .child(
            SliderRow::new(
                "ht-curve-black",
                "Black point",
                cv.black * 100.0,
                0.0..=50.0,
                |s: &mut State, v, done| {
                    s.halftone_live(done, |h| {
                        h.curve.black = (v / 100.0).min(h.curve.white - 0.01)
                    })
                },
            )
            .step(1.0)
            .unit("%")
            .default(d.black * 100.0)
            .help("Tones at or below this get no dot (tiny dots don't hold on film)")
            .build(s, k),
        )
        .child(
            SliderRow::new(
                "ht-curve-gamma",
                "Gamma",
                cv.gamma,
                0.3..=3.0,
                |s: &mut State, v, done| s.halftone_live(done, |h| h.curve.gamma = v),
            )
            .step(0.05)
            .default(d.gamma)
            .help("Above 1 the mid dots shrink, below 1 they grow")
            .build(s, k),
        )
        .child(
            SliderRow::new(
                "ht-curve-white",
                "White point",
                cv.white * 100.0,
                50.0..=100.0,
                |s: &mut State, v, done| {
                    s.halftone_live(done, |h| {
                        h.curve.white = (v / 100.0).max(h.curve.black + 0.01)
                    })
                },
            )
            .step(1.0)
            .unit("%")
            .default(d.white * 100.0)
            .help("Tones at or above this print solid")
            .build(s, k),
        )
}

// ── 5. check ──────────────────────────────────────────────────────────

fn check_section(s: &State, k: &Kit, look: Look) -> El {
    let mut c_ = col()
        .w_full()
        .gap(view_kit::ROW_GAP)
        .child(view_kit::group_label("Check"));
    if look.knockout() {
        c_ = c_.child(
            row()
                .key("ko-highlight-row")
                .w_full()
                .min_h(view_kit::ROW_H)
                .gap(10.0)
                .center_y()
                .child(icon(&icons::HIGHLIGHT, 14.0).color(c(0xe0559b)))
                .child(
                    text("Highlight dropped areas on the sheet")
                        .font(view_kit::BODY)
                        .color(txt())
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .max_lines(1),
                )
                .child(
                    Switch::new(s.ko_highlight_on())
                        .label("Highlight dropped areas on the sheet")
                        .hide_label()
                        .control_size(ControlSize::Mini)
                        .on_toggle(State::ko_toggle_highlight)
                        .build(k)
                        .key("ko-highlight")
                        .help(
                            "Marks dropped areas in pink while you adjust (never printed)"
                                .to_string(),
                        ),
                ),
        );
    }
    let white = if s.print.white_off {
        "none"
    } else if s.print.white_screen.is_some() {
        "halftoned"
    } else {
        "solid"
    };
    c_.child(
        row()
            .key("ht-white-info")
            .w_full()
            .gap(8.0)
            .padding(9.0)
            .radius(8.0)
            .fill(info_fill())
            .child(icon(&icons::INFO, 13.0).color(muted()).mt(1.0))
            .child(
                col()
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0)
                    .gap(3.0)
                    .child(
                        text(format!(
                            "White underbase under this design: {white} (sheet setting)."
                        ))
                        .font(view_kit::CAPTION)
                        .color(muted())
                        .w_full()
                        .wrap(),
                    )
                    .child(
                        press(row(), "ht-white-link", "Open White settings")
                            .help("Leave the tool and open the sheet's White settings".to_string())
                            .child(
                                text("Open White settings")
                                    .font(view_kit::CAPTION)
                                    .color(link()),
                            )
                            .on_press(State::open_white_settings),
                    ),
            ),
    )
    .child(view_kit::note("Compare with \\ or the tool bar.").key("ht-compare-hint"))
}

// ── pieces ────────────────────────────────────────────────────────────

/// Nothing selected: a dashed card asking for a design.
fn empty_state() -> El {
    canvas_with(|[w, h], _| dashed(Shape::new(), w, h, 12.0, c(0x3a404c)))
        .key("ht-empty")
        .w_full()
        .child(
            col()
                .w_full()
                .px(18.0)
                .py(22.0)
                .gap(10.0)
                .center()
                .child(icon(&icons::PICTURE, 34.0).color(muted()))
                .child(text("Select a design").font(LEAD).color(txt()))
                .child(
                    col()
                        .key("ht-empty-text")
                        .role("note")
                        .label("Click a design on the sheet to halftone it or knock out the shirt color.")
                        .gap(0.0)
                        .center()
                        .children(
                            [
                                "Click a design on the sheet to halftone",
                                "it or knock out the shirt color.",
                            ]
                            .map(|l| text(l).font(view_kit::CAPTION).color(muted())),
                        ),
                ),
        )
}

/// A dashed rounded outline, drawn into a shape.
fn dashed(mut sh: Shape, w: f32, h: f32, r: f32, color: Color) -> Shape {
    let (x0, y0, x1, y1) = (0.5, 0.5, w - 0.5, h - 0.5);
    // The outline as points: straight sides, quarter arcs at the corners.
    let mut pts: Vec<[f32; 2]> = Vec::new();
    let arc = |pts: &mut Vec<[f32; 2]>, cx: f32, cy: f32, a0: f32| {
        for i in 0..=8 {
            let a = (a0 + 90.0 * i as f32 / 8.0).to_radians();
            pts.push([cx + r * a.cos(), cy + r * a.sin()]);
        }
    };
    arc(&mut pts, x1 - r, y0 + r, 270.0);
    arc(&mut pts, x1 - r, y1 - r, 0.0);
    arc(&mut pts, x0 + r, y1 - r, 90.0);
    arc(&mut pts, x0 + r, y0 + r, 180.0);
    pts.push(pts[0]);
    // Walk it, 5 on, 4 off.
    let (on, off) = (5.0, 4.0);
    let mut seg: Vec<[f32; 2]> = Vec::new();
    let mut t = 0.0f32;
    for p in pts.windows(2) {
        let (a, b) = (p[0], p[1]);
        let len = (b[0] - a[0]).hypot(b[1] - a[1]);
        let mut u = 0.0;
        while u < len {
            let phase = t % (on + off);
            let left = if phase < on {
                on - phase
            } else {
                on + off - phase
            };
            let step = left.min(len - u);
            let at = |f: f32| {
                [
                    a[0] + (b[0] - a[0]) * f / len,
                    a[1] + (b[1] - a[1]) * f / len,
                ]
            };
            if phase < on {
                if seg.is_empty() {
                    seg.push(at(u));
                }
                seg.push(at(u + step));
            } else if seg.len() > 1 {
                sh = sh.stroke(std::mem::take(&mut seg), 1.0, color);
            } else {
                seg.clear();
            }
            u += step;
            t += step;
        }
    }
    if seg.len() > 1 {
        sh = sh.stroke(seg, 1.0, color);
    }
    sh
}

/// A clickable row or tile with the app's focus, hover and help.
fn press(e: El, key: impl Into<String>, label: impl Into<String>) -> El {
    let label = label.into();
    e.key(key.into())
        .role("button")
        .label(label)
        .focusable(true)
        .cursor(Cursor::Pointer)
        .help_delay(QUICK_TIP)
}

/// A square icon toggle (the eyedropper).
fn square(key: &str, ic: &'static Icon, on: bool, help: &str, f: fn(&mut State)) -> El {
    press(
        row()
            .size(28.0, 28.0)
            .radius(7.0)
            .center()
            .fill(if on { accent() } else { c(0x262b35) })
            .hover_fill(if on { c(0x7fa8ff) } else { c(0x2f3540) }),
        key,
        help,
    )
    .a11y_selected(on)
    .help(help.to_string())
    .child(icon(ic, 15.0).color(if on { c(0x111317) } else { secondary() }))
    .on_press(f)
}

/// How a footer button looks.
#[derive(Clone, Copy, PartialEq)]
enum Look_ {
    /// A plain filled button.
    Neutral,
    /// Remove (red).
    Danger,
}

fn button(
    key: &str,
    label: &str,
    ic: Option<&'static Icon>,
    look: Look_,
    help: &str,
    enabled: bool,
    f: impl Fn(&mut State) + 'static,
) -> El {
    let (fill, ink, line, hover) = match look {
        Look_::Neutral => (Some(c(0x262b35)), secondary(), None, c(0x2f3540)),
        Look_::Danger => (None, c(0xff8a7a), Some(c(0x5a3434)), c(0x2a1f22)),
    };
    let mut b = row()
        .key(key.to_string())
        .role("button")
        .label(label.to_string())
        .h(30.0)
        .px(10.0)
        .gap(6.0)
        .radius(7.0)
        .center()
        .help(help.to_string())
        .help_delay(QUICK_TIP);
    if let Some(f) = fill {
        b = b.fill(f);
    }
    if let Some(l) = line {
        b = b.border(1.0, l);
    }
    if let Some(ic) = ic {
        b = b.child(icon(ic, 14.0).color(ink));
    }
    b = b.child(
        text(label.to_string())
            .font(view_kit::BODY)
            .color(ink)
            .max_lines(1),
    );
    if enabled {
        b.focusable(true)
            .cursor(Cursor::Pointer)
            .hover_fill(hover)
            .on_press(f)
    } else {
        b.opacity(0.45)
    }
}

/// The ramp: the design's colors from the shirt (left) to the farthest
/// (right) on a 0–100 % difference scale, the dropped zone hatched, the
/// fade dotted, two handles for the thresholds, labels and values.
fn ramp(s: &State, k: &Kit, ko: knockout::Knockout) -> El {
    let colors = s.ko_ramp().unwrap_or_default();
    let (a, b) = (ko.start.clamp(0.0, 1.0), ko.end.clamp(0.0, 1.0));
    let grab = s.ko.grab;
    let bar = canvas_with(move |[w, h], _| {
        let mut sh = Shape::new();
        let n = colors.len().max(1);
        let bw = w / n as f32;
        for (i, rgb) in colors.iter().enumerate() {
            sh = sh.rect(
                [i as f32 * bw, 0.0, bw + 0.6, h],
                Color::srgb(((rgb[0] as u32) << 16) | ((rgb[1] as u32) << 8) | rgb[2] as u32),
            );
        }
        // Shirt shows: hatched.
        let xa = a * w;
        if xa > 0.5 {
            sh = sh.rect([0.0, 0.0, xa, h], c(0x000000).alpha(0.3));
            let mut t = 0.0;
            while t < xa + h {
                let (y0, y1) = ((t - xa).max(0.0), t.min(h));
                if y1 > y0 {
                    sh = sh.stroke(
                        vec![[t - y0, y0], [t - y1, y1]],
                        2.2,
                        c(0x000000).alpha(0.55),
                    );
                }
                t += 6.0;
            }
        }
        // Fades into dots: a dot grid.
        let xb = b * w;
        let mut y = 4.0;
        while y < h - 2.0 {
            let mut x = (xa / 6.0).ceil() * 6.0 + 3.0;
            while x < xb - 1.0 {
                sh = sh.rounded_rect([x - 1.3, y - 1.3, 2.6, 2.6], 1.3, c(0x000000).alpha(0.5));
                x += 6.0;
            }
            y += 6.0;
        }
        sh
    })
    .w(W)
    .h(RAMP_H);
    let bar = el()
        .absolute(0.0, OVER)
        .size(W, RAMP_H)
        .radius(7.0)
        .clip_rounded(7.0)
        .border(1.0, outline())
        .child(bar);
    let handles = canvas_with(move |[w, h], _| {
        let mut sh = Shape::new();
        for (i, v) in [a, b].into_iter().enumerate() {
            let x = (v * w).clamp(6.0, w - 6.0);
            let big = grab == Some(i as u8);
            let hw = if big { 7.0 } else { 6.0 };
            sh = sh
                .rounded_rect(
                    [x - hw - 1.0, -0.0, 2.0 * hw + 2.0, h],
                    4.0,
                    c(0x000000).alpha(0.45),
                )
                .rounded_rect([x - hw, 1.0, 2.0 * hw, h - 2.0], 3.5, c(0xd9dce1))
                .rect([x - 0.5, h / 2.0 - 5.0, 1.0, 10.0], c(0x4a505c));
        }
        sh
    })
    .key("ko-ramp")
    .role("slider")
    .label(format!(
        "Thresholds: the shirt shows up to {:.0} %, solid from {:.0} %. Drag a handle.",
        a * 100.0,
        b * 100.0
    ))
    .help(
        "Drag a handle: left, where the shirt shows; right, where the print turns solid. Double-click a handle to reset it"
            .to_string(),
    )
    .absolute(0.0, 0.0)
    .size(W, RAMP_H + 2.0 * OVER)
    .cursor(Cursor::ResizeEw)
    .on_drag(|s: &mut State, d: &mut Drag, tx: &mut Tx| {
        s.ko_ramp_drag(d.phase, d.x / d.w.max(1.0));
        tx.instant();
    })
    .on_double_press(State::ko_default_last_handle);
    let track = el()
        .key("ko-ramp-box")
        .w(W)
        .h(RAMP_H + 2.0 * OVER)
        .child(bar)
        .child(handles);
    // Zone labels: "Fades into dots" at the fade's start, "Prints solid"
    // on the right.
    let lead = (a * W).clamp(0.0, W - 180.0);
    let zones = row()
        .w_full()
        .child(el().w(lead))
        .child(
            text("Fades into dots")
                .font(view_kit::CAPTION)
                .color(secondary()),
        )
        .child(el().grow(1.0).min_w(8.0))
        .child(
            text("Prints solid")
                .font(view_kit::CAPTION)
                .color(secondary()),
        );
    let values = row()
        .w_full()
        .center_y()
        .child(threshold(
            s,
            k,
            "ko-start",
            "Shirt shows",
            ko.start,
            |k, v| k.start = v.min(k.end),
        ))
        .child(el().grow(1.0))
        .child(threshold(s, k, "ko-end", "Solid from", ko.end, |k, v| {
            k.end = v.max(k.start)
        }));
    col()
        .key("ko-ramp-group")
        .w_full()
        .gap(5.0)
        .child(track)
        .child(zones)
        .child(values)
}

/// "Shirt shows · 10 %": the value types in on click (keyboard access to
/// the ramp's handles).
fn threshold(
    s: &State,
    k: &Kit,
    key: &'static str,
    name: &'static str,
    v: f32,
    set: fn(&mut knockout::Knockout, f32),
) -> El {
    let pct = (v * 100.0).round();
    let help = match key {
        "ko-start" => "Colors this close to the shirt (or closer) drop out completely",
        _ => {
            "Colors this different from the shirt (or more) print solid; in between, they fade through dots"
        }
    };
    let editing = s.value_edit.as_deref() == Some(key);
    let value = if editing {
        NumberField::new(&s.value_field)
            .label(name)
            .range(0.0..=100.0)
            .step(1.0)
            .decimals(0)
            .suffix("%")
            .text_style(view_kit::NUM)
            .height(20.0)
            .width(Some(56.0))
            .select_all_on_focus(true)
            .on_edit(|s: &mut State| &mut s.value_field)
            .on_commit(move |s: &mut State, v| {
                if let Some(v) = v {
                    let v = (v as f32 / 100.0).clamp(0.0, 1.0);
                    s.edit_knockout(true, |k| set(k, v));
                }
                s.value_edit = None;
            })
            .on_focus_change(|s: &mut State, focused, _| {
                if !focused {
                    s.value_edit = None;
                }
            })
            .build(k)
            .key(format!("{key}-edit"))
    } else {
        press(
            row().px(3.0).h(20.0).radius(3.0).center_y().hover(raised()),
            format!("{key}-value"),
            format!("{name} {pct:.0}%: click to type a value"),
        )
        .cursor(Cursor::Text)
        .help(format!("{help} · click to type a value"))
        .child(
            text(format!("{pct:.0}%"))
                .font(view_kit::NUM)
                .color(muted()),
        )
        .on_press(move |s: &mut State, tx: &mut Tx| {
            s.value_edit = Some(key.to_string());
            s.value_field = NumberFieldState::new(Some(pct as f64));
            tx.focus(format!("{key}-edit"), false);
        })
    };
    row()
        .gap(4.0)
        .center_y()
        .child(
            row()
                .key(format!("{key}-label"))
                .child(text(name).font(view_kit::BODY).color(txt()))
                .help(format!("{help} · double-click to reset"))
                .on_double_press(move |s: &mut State| {
                    s.ko_default_threshold(u8::from(key == "ko-end"))
                }),
        )
        .child(text("·").font(view_kit::BODY).color(muted()))
        .child(value)
}

// ── the highlight on the sheet ────────────────────────────────────────

/// The pink overlay of what drops out, over the selected item on the
/// sheet (`z` canvas points per mm). View only: never part of the print.
pub fn highlight_overlay(s: &State) -> Option<El> {
    let i = s.primary()?;
    let px = s.ko_highlight(i)?;
    let it = s.items.get(i)?;
    let z = s.zoom;
    Some(
        el().key("ko-highlight-overlay")
            .absolute(it.x_mm * z, it.y_mm * z)
            .size(it.w_mm * z, it.h_mm() * z)
            .pixels_fit(&px, SurfaceFit::Stretch)
            .inert(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Item, Tool};
    use rune::{Env, Runtime};

    fn state() -> State {
        let mut s = State::default();
        let img = image::RgbaImage::from_fn(200, 100, |x, _| {
            let v = (x * 255 / 199) as u8;
            image::Rgba([v, v, v, 255])
        });
        s.items.push(Item::new("ramp.png", img, 50.8));
        s.tool = Tool::Halftone;
        s.preview_folded = true;
        s
    }

    fn has(rt: &Runtime<State>, key: &str) -> bool {
        rt.elements()
            .into_iter()
            .any(|e| !e.exiting && e.key.as_deref() == Some(key))
    }

    fn settle(rt: &mut Runtime<State>) {
        for _ in 0..40 {
            rt.frame(1.0 / 60.0);
        }
    }

    fn click(rt: &mut Runtime<State>, key: &str) {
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
        settle(rt);
    }

    /// The panel itself, top to bottom: shirt, look, screen, tone, check,
    /// footer, and the pink overlay on the sheet only with a knockout.
    #[test]
    fn the_panel_sets_shirt_look_screen_and_curve() {
        let mut rt = Runtime::new(
            state(),
            crate::view::view,
            (1440.0, 1400.0),
            Env::new(true, 1.0),
        );
        rt.frame(0.0);
        assert!(has(&rt, "ht-empty"), "nothing selected");
        assert!(has(&rt, "ht-lpi-test"), "the LPI test is always there");
        rt.state.select(Some(0));
        settle(&mut rt);
        assert!(has(&rt, "ht-shirt-0") && has(&rt, "ht-look"));
        assert!(!has(&rt, "ht-shape-0"), "Solid: no screen");
        // No shirt: Knockout waits.
        click(&mut rt, "ht-look-2");
        assert_eq!(rt.state.look(), Look::Solid);
        click(&mut rt, "ht-shirt-1");
        assert_eq!(rt.state.print.garment, Some(knockout::BLACK));
        click(&mut rt, "ht-look-3");
        assert_eq!(rt.state.look(), Look::Both);
        assert!(has(&rt, "ko-ramp") && has(&rt, "ko-highlight-overlay"));
        assert!(has(&rt, "ht-between") && has(&rt, "ht-from"));
        // The diamond, once, for both.
        click(&mut rt, "ht-shape-2");
        let it = &rt.state.items[0];
        assert_eq!(
            it.halftone.unwrap().pattern,
            opendtf_rip::art_halftone::Pattern::Diamond
        );
        assert!(matches!(
            it.edits.knockout.unwrap().screen,
            knockout::Screen::Halftone {
                pattern: opendtf_rip::art_halftone::Pattern::Diamond,
                ..
            }
        ));
        // The fade curve: Edit, a preset, double-click back to Linear.
        assert!(!has(&rt, "ht-curve-graph"));
        click(&mut rt, "ht-curve-edit");
        assert!(has(&rt, "ht-curve-graph"));
        click(&mut rt, "ht-curve-preset-0");
        assert_eq!(rt.state.items[0].halftone.unwrap().curve, FadeCurve::SOFT);
        assert_eq!(
            rt.state.items[0].edits.knockout.unwrap().curve,
            FadeCurve::SOFT
        );
        assert_eq!(
            curve_summary(&FadeCurve::SOFT),
            "Gamma 1.25 · black point 6% · white point 96%"
        );
        rt.state.set_curve_preset(1);
        assert!(rt.state.items[0].halftone.unwrap().curve.is_linear());
        // Highlight off, then Remove.
        click(&mut rt, "ko-highlight");
        assert!(!rt.state.ko_highlight_on());
        assert!(!has(&rt, "ko-highlight-overlay"));
        click(&mut rt, "ht-remove");
        assert_eq!(rt.state.look(), Look::Solid);
        // Open White settings leaves the tool for the White section.
        click(&mut rt, "ht-white-link");
        assert_eq!(rt.state.tool, Tool::Select);
        assert!(!rt.state.collapsed[2]);
    }

    #[test]
    fn the_lpi_button_opens_the_test_dialog_with_the_designs_shape() {
        let mut s = state();
        s.select(Some(0));
        s.set_look(Look::Halftone);
        s.halftone_live(true, |h| h.pattern = 3);
        let mut rt = Runtime::new(s, crate::view::view, (1440.0, 1400.0), Env::new(true, 1.0));
        settle(&mut rt);
        click(&mut rt, "ht-lpi-test");
        assert!(rt.state.lpi.open);
        assert_eq!(
            rt.state.lpi.test.pattern,
            opendtf_rip::art_halftone::Pattern::Square
        );
        assert!(has(&rt, "lpi-add"), "the dialog is up");
    }
}
