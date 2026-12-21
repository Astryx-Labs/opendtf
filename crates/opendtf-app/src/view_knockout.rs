//! The Knockout group of the Halftone tool: a guided flow (Design → Shirt
//! → Tune) instead of a wall of sliders, and the pink "Highlight on the
//! sheet" overlay of what drops out. State and logic: `knockout_ui.rs`.
//! Colors are dark-palette tokens through [`c`] (both themes, `theme.rs`).

use opendtf_rip::knockout::{self, Screen};
use rune::{
    Color, Cursor, Drag, El, Icon, Shape, SurfaceFit, TextStyle, Tx, canvas_with, col, el, icon,
    row, text,
};
use rune_kit::{ControlSize, Kit, NumberField, NumberFieldState, Switch, TextInput};

use crate::colorpick::{ColorTarget, color_well, to_hex};
use crate::knockout_ui::{Choice, Preset, SCREENS, Step, screen_for, screen_index};
use crate::tools::Pick;
use crate::view::{QUICK_TIP, c, muted, txt};
use crate::view_edit::rgb_color;
use crate::view_kit::{self, SliderRow};
use crate::{State, icons};

const NAME: &str = "Knockout";
/// Width of the panel's content.
const W: f32 = view_kit::INNER;
/// The ramp: bar height, handle overhang above and below.
const RAMP_H: f32 = 28.0;
const OVER: f32 = 6.0;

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

/// The Knockout group: header with the status, the step bar, the step.
pub fn knockout_group(s: &State, k: &Kit, layer: &mut Vec<El>) -> El {
    let step = s.ko_step();
    let open = !s.folded.contains(&NAME);
    let head = view_kit::header_tinted(
        format!("grp-{NAME}"),
        NAME,
        open,
        Some(s.ko_status().to_string()),
        if step == Step::Tune {
            on_green()
        } else {
            muted()
        },
        |s: &mut State| s.toggle_group(NAME),
    );
    let mut sec = col()
        .key("ko-group")
        .w_full()
        .border_sides([0.0, 0.0, 1.0, 0.0], view_kit::line())
        .child(head);
    if !open {
        return sec;
    }
    let (body, footer) = match step {
        Step::Design => (design_step(), None),
        Step::Shirt => shirt_step(s),
        Step::Color => color_step(s, k, layer),
        Step::Tune => tune_step(s, k),
    };
    sec = sec.child(
        col()
            .w_full()
            .px(view_kit::PAD)
            .pb(if footer.is_some() { 12.0 } else { 14.0 })
            .gap(12.0)
            .child(step_bar(step))
            .child(body),
    );
    if let Some(f) = footer {
        sec = sec.child(
            row()
                .key("ko-footer")
                .w_full()
                .px(view_kit::PAD)
                .py(10.0)
                .gap(8.0)
                .center_y()
                .border_sides([1.0, 0.0, 0.0, 0.0], view_kit::line())
                .children(f),
        );
    }
    sec
}

// ── pieces ────────────────────────────────────────────────────────────

/// What a finished step's button does.
type StepBack = fn(&mut State);

/// Design → Shirt → Tune, the current step filled, done steps checked.
fn step_bar(step: Step) -> El {
    let at = match step {
        Step::Design => 0,
        Step::Shirt | Step::Color => 1,
        Step::Tune => 2,
    };
    let mut r = row()
        .key("ko-steps")
        .role("list")
        .label(format!(
            "Step {} of 3: {}",
            at + 1,
            ["Design", "Shirt", "Tune"][at]
        ))
        .w_full()
        .gap(6.0)
        .pt(4.0)
        .center_y();
    for (i, name) in ["Design", "Shirt", "Tune"].into_iter().enumerate() {
        if i > 0 {
            r = r.child(el().grow(1.0).h(1.0).fill(card_line()));
        }
        let dot = row().size(18.0, 18.0).radius(9.0).center();
        let dot = if i < at {
            dot.fill(picked_fill())
                .child(icon(&icons::CHECK, 11.0).color(link()))
        } else if i == at {
            dot.fill(accent())
                .child(text((i + 1).to_string()).font(STRONG).color(c(0x111317)))
        } else {
            dot.border(1.0, outline()).child(
                text((i + 1).to_string())
                    .font(view_kit::BODY)
                    .color(muted()),
            )
        };
        let label = text(name)
            .font(if i == at { STRONG } else { view_kit::BODY })
            .color(if i < at {
                link()
            } else if i == at {
                txt()
            } else {
                muted()
            });
        // A finished step is a button back to it (Design: pick another
        // design; Shirt: choose another shirt).
        let back: Option<(StepBack, &str)> = match (i < at, i) {
            (true, 0) => Some((State::ko_change_design, "Choose another design")),
            (true, 1) => Some((State::ko_change_shirt, "Choose another shirt")),
            _ => None,
        };
        r = match back {
            Some((f, help)) => r.child(
                press(
                    row()
                        .gap(6.0)
                        .center_y()
                        .px(2.0)
                        .py(2.0)
                        .radius(4.0)
                        .hover(c(0x23272f)),
                    format!("ko-step-{i}"),
                    help.to_string(),
                )
                .help(help.to_string())
                .child(dot)
                .child(label)
                .on_press(f),
            ),
            None => r.child(dot).child(label),
        };
    }
    r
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

/// Step 1: nothing selected.
fn design_step() -> El {
    canvas_with(|[w, h], _| dashed(Shape::new(), w, h, 12.0, c(0x3a404c)))
        .key("ko-empty")
        .w_full()
        .child(
            col()
                .w_full()
                .px(18.0)
                .py(24.0)
                .gap(10.0)
                .center()
                .child(icon(&icons::PICTURE, 36.0).color(muted()))
                .child(text("Select a design to knock out").font(LEAD).color(txt()))
                .child(
                    col()
                        .key("ko-empty-text")
                        .role("note")
                        .label("Click a design on the sheet. Knockout then lets the shirt show through where the design matches its color.")
                        .gap(0.0)
                        .center()
                        .children(
                            [
                                "Click a design on the sheet. Knockout then",
                                "lets the shirt show through where the",
                                "design matches its color.",
                            ]
                            .map(|l| text(l).font(view_kit::CAPTION).color(muted())),
                        ),
                ),
        )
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

/// A link-style "Change".
fn change(key: &str, help: &str, f: fn(&mut State)) -> El {
    press(
        row().px(6.0).py(4.0).radius(4.0).hover(c(0x23272f)),
        key,
        format!("Change: {help}"),
    )
    .help(help.to_string())
    .child(
        text(if key == "ko-change-shirt" {
            "Change shirt"
        } else {
            "Change"
        })
        .font(view_kit::BODY)
        .color(link()),
    )
    .on_press(f)
}

/// The selected design: thumbnail, name, size, Change.
fn design_chip(s: &State) -> El {
    let Some(it) = s.item() else { return el() };
    let size = if s.inch {
        format!("{:.2} × {:.2} in", it.w_mm / 25.4, it.h_mm() / 25.4)
    } else {
        format!("{:.0} × {:.0} mm", it.w_mm, it.h_mm())
    };
    row()
        .key("ko-design")
        .w_full()
        .gap(10.0)
        .padding(7.0)
        .center_y()
        .radius(9.0)
        .fill(raised())
        .border(1.0, card_line())
        .child(
            el().size(34.0, 34.0)
                .radius(6.0)
                .clip_rounded(6.0)
                .fill(c(0x2f333c))
                .pixels_fit(&it.thumb, SurfaceFit::Fill),
        )
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(1.0)
                .child(text(it.name.clone()).font(STRONG).color(txt()).max_lines(1))
                .child(text(size).font(view_kit::CAPTION).color(muted())),
        )
        .child(change(
            "ko-change-design",
            "Select another design on the sheet",
            State::ko_change_design,
        ))
}

/// A round color swatch; `rainbow` draws the Color… wheel.
fn dot(rgb: Option<[u8; 3]>, d: f32) -> El {
    match rgb {
        Some(rgb) => el()
            .size(d, d)
            .radius(d / 2.0)
            .fill(rgb_color(rgb))
            .border(1.0, c(0x4a505c)),
        None => canvas_with(|[w, h], _| {
            // A color wheel: wedges around the hue circle.
            let (cx, cy, r) = (w / 2.0, h / 2.0, w.min(h) / 2.0);
            let mut sh = Shape::new();
            let n = 48;
            for i in 0..n {
                let a0 = (i as f32 / n as f32 * 360.0 - 90.0).to_radians();
                let a1 = ((i + 1) as f32 / n as f32 * 360.0 - 90.0 + 0.8).to_radians();
                let rgb = crate::colorpick::hsv_to_rgb(i as f32 / n as f32 * 360.0, 0.72, 0.9);
                sh = sh.fill(
                    vec![
                        [cx, cy],
                        [cx + r * a0.cos(), cy + r * a0.sin()],
                        [cx + r * a1.cos(), cy + r * a1.sin()],
                    ],
                    Color::srgb(((rgb[0] as u32) << 16) | ((rgb[1] as u32) << 8) | rgb[2] as u32),
                );
            }
            sh
        })
        .size(d, d)
        .radius(d / 2.0)
        .border(1.0, c(0x4a505c)),
    }
}

fn choice_name(c: Choice) -> &'static str {
    match c {
        Choice::Black => "Black",
        Choice::White => "White",
        Choice::Color => "Color",
    }
}

fn choice_rgb(s: &State, ch: Choice) -> Option<[u8; 3]> {
    match ch {
        Choice::Black => Some(knockout::BLACK),
        Choice::White => Some(knockout::WHITE),
        Choice::Color => s.ko.color,
    }
}

fn choice_help(ch: Choice) -> &'static str {
    match ch {
        Choice::Black => "A black shirt: dark areas of the design become open shirt",
        Choice::White => "A white shirt: light areas of the design become open shirt",
        Choice::Color => "Any other shirt color: pick it on the sheet",
    }
}

/// How a footer button looks.
#[derive(Clone, Copy, PartialEq)]
enum Look {
    /// The step's main action (light fill, dark ink).
    Primary,
    /// A plain outlined button.
    Outline,
    /// A toggle, on.
    Pressed,
    /// A toggle, off.
    Neutral,
    /// Remove (red).
    Danger,
}

fn button(
    key: &str,
    label: &str,
    ic: Option<&'static Icon>,
    look: Look,
    help: &str,
    enabled: bool,
    f: impl Fn(&mut State) + 'static,
) -> El {
    let (fill, ink, line, hover) = match look {
        Look::Primary => (Some(c(0xe6e8ec)), c(0x111317), None, c(0xd9dce1)),
        Look::Outline => (None, secondary(), Some(outline()), c(0x23272f)),
        Look::Pressed => (Some(c(0x1f3350)), c(0xcfe4ff), None, c(0x2e4a7a)),
        Look::Neutral => (Some(c(0x262b35)), secondary(), None, c(0x2f3540)),
        Look::Danger => (None, c(0xff8a7a), Some(c(0x5a3434)), c(0x2a1f22)),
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
            .font(if look == Look::Primary || look == Look::Pressed {
                STRONG
            } else {
                view_kit::BODY
            })
            .color(ink)
            .max_lines(1),
    );
    if look == Look::Pressed {
        b = b.a11y_selected(true);
    }
    if enabled {
        b.focusable(true)
            .cursor(Cursor::Pointer)
            .hover_fill(hover)
            .on_press(f)
    } else {
        b.opacity(0.45)
    }
}

/// Back and Next: Tune.
fn back_next(s: &State) -> Vec<El> {
    let can = s.ko_draft_garment().is_some();
    vec![
        button(
            "ko-back",
            "Back",
            None,
            Look::Outline,
            "Back one step",
            true,
            State::ko_back,
        ),
        button(
            "ko-next",
            "Next: Tune",
            None,
            Look::Primary,
            if can {
                "Turn the knockout on and fine-tune it"
            } else {
                "Pick the shirt color first"
            },
            can,
            State::ko_next,
        )
        .grow(1.0),
    ]
}

// ── step 2: the shirt ─────────────────────────────────────────────────

fn shirt_step(s: &State) -> (El, Option<Vec<El>>) {
    let now = s.ko_choice();
    let mut tiles = row()
        .key("ko-shirt")
        .role("radiogroup")
        .label("Shirt")
        .w_full()
        .gap(8.0);
    for ch in [Choice::Black, Choice::White, Choice::Color] {
        let on = ch == now;
        let name = if ch == Choice::Color {
            "Color…"
        } else {
            choice_name(ch)
        };
        tiles = tiles.child(
            press(
                col()
                    .role("radio")
                    .a11y_selected(on)
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0)
                    .pt(12.0)
                    .pb(10.0)
                    .gap(8.0)
                    .center()
                    .radius(10.0)
                    .fill(if on { picked_fill() } else { raised() })
                    .border(
                        if on { 2.0 } else { 1.0 },
                        if on { accent() } else { card_line() },
                    )
                    .hover_fill(if on { picked_fill() } else { c(0x23272f) }),
                format!("ko-shirt-{}", choice_name(ch).to_lowercase()),
                name,
            )
            .role("radio")
            .help(choice_help(ch).to_string())
            .child(dot(
                if ch == Choice::Color {
                    None
                } else {
                    choice_rgb(s, ch)
                },
                44.0,
            ))
            .child(
                text(name)
                    .font(if on { STRONG } else { view_kit::BODY })
                    .color(if on { txt() } else { secondary() }),
            )
            .on_press(move |s: &mut State| s.ko_choose(ch)),
        );
    }
    let info = match now {
        Choice::Black => {
            "Black keeps the dark areas of the design as open shirt. You can fine-tune how much drops out on the next step."
        }
        Choice::White => {
            "White keeps the light areas of the design as open shirt. You can fine-tune how much drops out on the next step."
        }
        Choice::Color => {
            "Pick the shirt color on the sheet; areas of the design close to it become open shirt."
        }
    };
    let body = col()
        .w_full()
        .gap(12.0)
        .child(design_chip(s))
        .child(
            col()
                .w_full()
                .gap(3.0)
                .pt(4.0)
                .child(text("What color is the shirt?").font(LEAD).color(txt()))
                .child(view_kit::note(
                    "Ink that matches the shirt is left off, so the shirt shows through. Prints feel lighter and softer.",
                )),
        )
        .child(tiles)
        .child(info_box(info));
    (body, Some(back_next(s)))
}

fn info_box(t: &str) -> El {
    row()
        .key("ko-info")
        .w_full()
        .gap(8.0)
        .padding(10.0)
        .radius(8.0)
        .fill(info_fill())
        .child(icon(&icons::INFO, 14.0).color(muted()).mt(1.0))
        .child(
            text(t.to_string())
                .font(view_kit::CAPTION)
                .color(muted())
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .wrap(),
        )
}

// ── step 2b: pick the shirt color ─────────────────────────────────────

fn color_step(s: &State, k: &Kit, layer: &mut Vec<El>) -> (El, Option<Vec<El>>) {
    let armed = s.tools.pick == Pick::Garment;
    let mut compact = row()
        .key("ko-shirt")
        .role("radiogroup")
        .label("Shirt")
        .w_full()
        .gap(6.0);
    for ch in [Choice::Black, Choice::White, Choice::Color] {
        let on = ch == Choice::Color;
        compact = compact.child(
            press(
                row()
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0)
                    .h(30.0)
                    .px(8.0)
                    .gap(7.0)
                    .center_y()
                    .radius(8.0)
                    .fill(if on { picked_fill() } else { raised() })
                    .border(
                        if on { 2.0 } else { 1.0 },
                        if on { accent() } else { card_line() },
                    )
                    .hover_fill(if on { picked_fill() } else { c(0x23272f) }),
                format!("ko-shirt-{}", choice_name(ch).to_lowercase()),
                choice_name(ch),
            )
            .role("radio")
            .a11y_selected(on)
            .help(choice_help(ch).to_string())
            .child(dot(choice_rgb(s, ch), 16.0))
            .child(
                text(choice_name(ch))
                    .font(if on { STRONG } else { view_kit::BODY })
                    .color(if on { txt() } else { secondary() }),
            )
            .on_press(move |s: &mut State| s.ko_choose(ch)),
        );
    }
    let card = row()
        .key("ko-pick-card")
        .w_full()
        .gap(10.0)
        .padding(12.0)
        .radius(10.0)
        .fill(if armed { c(0x1d2a3a) } else { info_fill() })
        .border(1.0, if armed { c(0x2f4a70) } else { card_line() })
        .child(
            row()
                .size(30.0, 30.0)
                .radius(8.0)
                .center()
                .fill(if armed { accent() } else { c(0x262b35) })
                .child(icon(&icons::DROPPER, 15.0).color(if armed {
                    c(0x111317)
                } else {
                    secondary()
                })),
        )
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(3.0)
                .child(
                    text("Click the shirt color on the sheet")
                        .font(LEAD)
                        .color(if armed { c(0xcfe4ff) } else { txt() }),
                )
                .child(
                    text(if armed {
                        "The eyedropper is on. Click the color in the design that should become shirt. Esc stops picking."
                    } else {
                        "Turn the eyedropper on to pick it from the design, or type its hex value."
                    })
                    .font(view_kit::CAPTION)
                    .color(if armed { c(0xb4d0ff) } else { muted() })
                    .w_full()
                    .wrap(),
                ),
        );
    let hex = TextInput::new(&s.ko.hex)
        .label("Shirt color hex")
        .placeholder("RRGGBB")
        .on_edit(|s: &mut State| {
            s.ko.hex_focused = true;
            &mut s.ko.hex
        })
        .on_action(|s: &mut State, _: &mut Tx| s.ko_hex_commit())
        .on_blur(|s: &mut State, _: &mut Tx| s.ko_hex_commit())
        .width(None)
        .build(k)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .key("ko-hex");
    let square = |key: &str, ic: &'static Icon, on: bool, help: &str, f: fn(&mut State)| {
        press(
            row()
                .size(30.0, 30.0)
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
    };
    let fields = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(color_well(s, k, layer, ColorTarget::Knockout, 30.0))
        .child(text("Hex").font(view_kit::BODY).color(muted()))
        .child(hex)
        .child(square(
            "ko-dropper",
            &icons::DROPPER,
            armed,
            if armed {
                "Picking from the design (Esc stops)"
            } else {
                "Pick from the design"
            },
            State::ko_toggle_dropper,
        ))
        .child(square(
            "ko-picker",
            &icons::PALETTE,
            false,
            "Open the color picker",
            |s: &mut State| s.toggle_picker(ColorTarget::Knockout),
        ));
    let mut body = col()
        .w_full()
        .gap(12.0)
        .child(compact)
        .child(card)
        .child(fields);
    let recent = &s.prefs.prefs.recent_shirts;
    if !recent.is_empty() {
        let mut r = row()
            .key("ko-recent")
            .w_full()
            .gap(7.0)
            .center_y()
            .child(text("Recent").font(view_kit::BODY).color(muted()).mr(2.0));
        for (n, rgb) in recent.iter().copied().enumerate() {
            let hex = to_hex(rgb);
            r = r.child(
                press(
                    dot(Some(rgb), 20.0),
                    format!("ko-recent-{n}"),
                    format!("Shirt color {hex}"),
                )
                .help(hex)
                .on_press(move |s: &mut State| s.ko_set_color(rgb)),
            );
        }
        body = body.child(r);
    }
    (body, Some(back_next(s)))
}

// ── step 3: tune ──────────────────────────────────────────────────────

fn tune_step(s: &State, k: &Kit) -> (El, Option<Vec<El>>) {
    let Some(it) = s.item() else {
        return (el(), None);
    };
    let Some(ko) = it.edits.knockout else {
        return (el(), None);
    };
    let g = ko.garment;
    let shirt = match Choice::of(g) {
        Choice::Black => "Black shirt".to_string(),
        Choice::White => "White shirt".to_string(),
        Choice::Color => format!("Color shirt · {}", to_hex(g)),
    };
    let chip = row()
        .key("ko-shirt-chip")
        .w_full()
        .gap(10.0)
        .px(9.0)
        .py(7.0)
        .center_y()
        .radius(9.0)
        .fill(raised())
        .border(1.0, card_line())
        .child(dot(Some(g), 22.0))
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(1.0)
                .child(text(shirt).font(STRONG).color(txt()).max_lines(1))
                .child(
                    text(it.name.clone())
                        .font(view_kit::CAPTION)
                        .color(muted())
                        .max_lines(1),
                ),
        )
        .child(change(
            "ko-change-shirt",
            "Choose another shirt color",
            State::ko_change_shirt,
        ));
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
    let highlight = row()
        .key("ko-highlight-row")
        .w_full()
        .gap(10.0)
        .px(10.0)
        .py(8.0)
        .center_y()
        .radius(8.0)
        .fill(info_fill())
        .child(icon(&icons::HIGHLIGHT, 15.0).color(c(0xe0559b)))
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(1.0)
                .child(
                    text("Highlight on the sheet")
                        .font(view_kit::BODY)
                        .color(txt()),
                )
                .child(
                    text("Marks dropped areas in pink while you adjust")
                        .font(view_kit::CAPTION)
                        .color(muted())
                        .w_full()
                        .wrap(),
                ),
        )
        .child(
            Switch::new(s.ko_highlight_on())
                .label("Highlight on the sheet")
                .hide_label()
                .control_size(ControlSize::Mini)
                .on_toggle(State::ko_toggle_highlight)
                .build(k)
                .key("ko-highlight")
                .help("Marks dropped areas in pink while you adjust (never printed)".to_string()),
        );
    let mut body = col()
        .w_full()
        .gap(10.0)
        .child(chip)
        .child(view_kit::group_label("How much drops out"))
        .child(seg.build())
        .child(ramp(s, k, ko))
        .child(highlight)
        .child(view_kit::group_label("Fade pattern"))
        .child(pattern_tiles(ko.screen));
    if let Screen::Halftone { lpi, angle_deg, .. } = ko.screen {
        body = body.child(
            col()
                .w_full()
                .gap(view_kit::ROW_GAP)
                .child(
                    SliderRow::new(
                        "ko-lpi",
                        "Frequency",
                        lpi,
                        15.0..=65.0,
                        |s: &mut State, v, done| {
                            s.edit_knockout(done, |k| {
                                if let Screen::Halftone { lpi, .. } = &mut k.screen {
                                    *lpi = v;
                                }
                            })
                        },
                    )
                    .step(1.0)
                    .unit("lpi")
                    .default(knockout::DEFAULT_LPI)
                    .help("Lines per inch of the fade's dots")
                    .build(s, k),
                )
                .child(view_kit::row_note(
                    "35 suits most DTF films. Lower gives bigger, bolder dots.",
                ))
                .child(
                    SliderRow::new(
                        "ko-angle",
                        "Angle",
                        angle_deg,
                        0.0..=90.0,
                        |s: &mut State, v, done| {
                            s.edit_knockout(done, |k| {
                                if let Screen::Halftone { angle_deg, .. } = &mut k.screen {
                                    *angle_deg = v;
                                }
                            })
                        },
                    )
                    .step(0.5)
                    .unit("°")
                    .default(knockout::DEFAULT_ANGLE)
                    .help("Off the horizontal, so dot rows don't line up with the print passes")
                    .build(s, k),
                ),
        );
    } else {
        body = body.child(view_kit::note(
            "FM scatters fine dots instead of a regular screen: no frequency or angle.",
        ));
    }
    let preview_on = s.print.garment == Some(g);
    let footer = vec![
        button(
            "ko-preview",
            "Preview on shirt",
            Some(&icons::EYE),
            if preview_on {
                Look::Pressed
            } else {
                Look::Neutral
            },
            if preview_on {
                "Showing the sheet on this shirt color: click for the film look"
            } else {
                "Show the sheet on this shirt color (Preview → On garment)"
            },
            true,
            State::ko_toggle_preview,
        )
        .grow(1.0)
        .shrink()
        .min_w(0.0),
        button(
            "ko-remove",
            "Remove",
            Some(&icons::TRASH),
            Look::Danger,
            "Remove the knockout (undo brings it back)",
            true,
            State::ko_remove,
        ),
    ];
    (body, Some(footer))
}

/// The four fade patterns as tiles with an icon.
fn pattern_tiles(screen: Screen) -> El {
    let now = screen_index(screen);
    let icons_: [&'static Icon; 4] = [
        &icons::PAT_DOTS,
        &icons::PAT_LINES,
        &icons::PAT_GRID,
        &icons::PAT_FM,
    ];
    let helps = [
        "Round halftone dots",
        "A line screen",
        "Square dots on a grid",
        "FM (error diffusion): fine scattered dots instead of a regular screen",
    ];
    let mut r = row()
        .key("ko-pattern")
        .role("radiogroup")
        .label("Fade pattern")
        .w_full()
        .gap(7.0);
    for i in 0..4 {
        let on = i == now;
        r = r.child(
            press(
                col()
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0)
                    .pt(9.0)
                    .pb(7.0)
                    .gap(5.0)
                    .center()
                    .radius(8.0)
                    .fill(if on { picked_fill() } else { raised() })
                    .border(
                        if on { 2.0 } else { 1.0 },
                        if on { accent() } else { card_line() },
                    )
                    .hover_fill(if on { picked_fill() } else { c(0x23272f) }),
                format!("ko-pattern-{i}"),
                SCREENS[i],
            )
            .role("radio")
            .a11y_selected(on)
            .help(helps[i].to_string())
            .child(icon(icons_[i], 22.0).color(if on { txt() } else { secondary() }))
            .child(
                text(SCREENS[i])
                    .font(if on { STRONG } else { view_kit::BODY })
                    .color(if on { txt() } else { secondary() }),
            )
            .on_press(move |s: &mut State| {
                s.edit_knockout(true, |k| k.screen = screen_for(i, k.screen))
            }),
        );
    }
    r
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
