//! The inspector's shared components: section headers, group labels and
//! the one-line rows (slider, select, segmented, switch, info) every print
//! section and editing group is built from, so the whole right rail lines
//! up on one grid: 12 pt side padding, a 92 pt label column, controls in
//! the middle, a 56 pt value column on the right, 12 pt body text.
//!
//! Colors are dark-palette tokens through [`c`], so both themes follow
//! (`theme.rs`).

use std::rc::Rc;

use rune::tok::type_;
use rune::{Color, Cursor, El, GridTrack, TextStyle, Tx, col, el, icon, row, text};
use rune_kit::{ControlSize, Kit, NumberField, NumberFieldState, Placement, Popover, Switch};

use crate::State;
use crate::icons;
use crate::view::{c, muted, txt};

/// Panel side padding.
pub const PAD: f32 = 12.0;
/// The label column of every row.
pub const LABEL_W: f32 = 92.0;
/// The numeric value column of slider rows.
pub const VALUE_W: f32 = 52.0;
/// Gap between a row's columns.
pub const COL_GAP: f32 = 8.0;
/// Height of a one-line control row.
pub const ROW_H: f32 = 26.0;
/// Height of compact controls (select buttons, segmented groups).
pub const CONTROL_H: f32 = 24.0;
/// Gap between rows inside a section.
pub const ROW_GAP: f32 = 6.0;
/// Height of a section header bar.
pub const HEADER_H: f32 = 34.0;
/// Width of the content inside the 320 pt panel.
pub const INNER: f32 = 320.0 - 2.0 * PAD;

/// Body text: 12 pt.
pub const BODY: TextStyle = TextStyle::new(12.0, 400.0);
/// Numbers: 12 pt with tabular figures, so value columns line up.
pub const NUM: TextStyle = TextStyle::new(12.0, 400.0).features("'tnum' 1");
/// Captions and descriptions under a row.
pub const CAPTION: TextStyle = TextStyle::new(11.0, 400.0).lh(15.0);
/// Tiny captions (slider end labels).
pub const TINY: TextStyle = TextStyle::new(10.0, 400.0);
/// Uppercase group labels.
pub const GROUP: TextStyle = TextStyle::new(10.5, 600.0).tracking(0.7);

// ── palette ───────────────────────────────────────────────────────────

pub fn line() -> Color {
    c(0x262a33)
}
fn well() -> Color {
    c(0x121419)
}
fn well_line() -> Color {
    c(0x2a2e37)
}
pub(crate) fn raised() -> Color {
    c(0x1d2027)
}
pub(crate) fn hover() -> Color {
    c(0x23272f)
}
fn track() -> Color {
    c(0x343a45)
}
fn track_fill() -> Color {
    c(0x8a92a0)
}
fn knob() -> Color {
    c(0xd9dce1)
}
fn knob_line() -> Color {
    c(0x4a505c)
}
pub fn warn_col() -> Color {
    c(0xe5b94e)
}

// ── text ──────────────────────────────────────────────────────────────

/// A muted 12 pt label.
pub fn label(t: impl Into<String>) -> El {
    text(t.into()).font(BODY).color(muted())
}

/// A primary 12 pt value.
pub fn value(t: impl Into<String>) -> El {
    text(t.into()).font(BODY).color(txt())
}

/// A muted caption line (wraps).
pub fn note(t: impl Into<String>) -> El {
    text(t.into()).font(CAPTION).color(muted()).w_full().wrap()
}

/// A caption under a control, indented to the control column.
pub fn row_note(t: impl Into<String>) -> El {
    row().w_full().child(el().w(LABEL_W + COL_GAP)).child(
        text(t.into())
            .font(CAPTION)
            .color(muted())
            .grow(1.0)
            .shrink()
            .min_w(0.0)
            .wrap(),
    )
}

/// A warning line (amber, wraps).
pub fn warn(t: impl Into<String>) -> El {
    text(t.into())
        .font(CAPTION)
        .color(warn_col())
        .w_full()
        .wrap()
}

/// The one muted line a section shows when it has nothing to show.
pub fn empty(t: impl Into<String>) -> El {
    text(t.into())
        .font(CAPTION)
        .color(muted())
        .w_full()
        .wrap()
        .py(2.0)
}

/// The fixed label column (muted, one line).
pub fn label_col(t: impl Into<String>) -> El {
    row().w(LABEL_W).center_y().child(
        text(t.into())
            .font(BODY)
            .color(muted())
            .max_lines(1)
            .shrink()
            .min_w(0.0),
    )
}

// ── section header & groups ───────────────────────────────────────────

/// A section's header bar: chevron, title, a muted summary on the right.
/// The whole bar toggles the section.
pub fn header(
    key: impl Into<String>,
    title: &str,
    open: bool,
    summary: Option<String>,
    toggle: impl Fn(&mut State) + 'static,
) -> El {
    header_tinted(key, title, open, summary, muted(), toggle)
}

/// [`header`] with the summary in `tint` (a status: "On" in green).
pub fn header_tinted(
    key: impl Into<String>,
    title: &str,
    open: bool,
    summary: Option<String>,
    tint: Color,
    toggle: impl Fn(&mut State) + 'static,
) -> El {
    row()
        .key(key.into())
        .role("button")
        .label(title.to_string())
        .focusable(true)
        .w_full()
        .h(HEADER_H)
        .px(PAD - 2.0)
        .gap(4.0)
        .center_y()
        .cursor(Cursor::Pointer)
        .hover(raised())
        .child(
            icon(
                if open {
                    &icons::CHEVRON
                } else {
                    &icons::CHEVRON_RIGHT
                },
                12.0,
            )
            .color(muted()),
        )
        .child(
            text(title.to_string())
                .font(type_::TITLE)
                .color(txt())
                .max_lines(1),
        )
        .child(el().grow(1.0).min_w(8.0))
        .children(summary.filter(|t| !t.is_empty()).map(|t| {
            text(t)
                .font(BODY)
                .color(tint)
                .max_lines(1)
                .shrink()
                .min_w(0.0)
                .key("summary")
        }))
        .on_press(move |s: &mut State| toggle(s))
}

/// A whole section: the header, the body when open, a 1 pt divider below.
pub fn section(head: El, open: bool, body: El) -> El {
    let mut c = col()
        .w_full()
        .border_sides([0.0, 0.0, 1.0, 0.0], line())
        .child(head);
    if open {
        c = c.child(body_col().pb(14.0).child(body));
    }
    c
}

/// The padded column a section's rows sit in.
pub fn body_col() -> El {
    col().w_full().px(PAD).gap(ROW_GAP)
}

/// A column of rows with the standard row gap (no padding).
pub fn rows() -> El {
    col().w_full().gap(ROW_GAP)
}

/// Small uppercase group label: 12 pt above, 6 pt below (with the row gap).
pub fn group_label(t: &str) -> El {
    text(t.to_uppercase())
        .font(GROUP)
        .color(muted())
        .pt(6.0)
        .key(format!("group-{t}"))
}

/// A thin full-width divider.
pub fn divider() -> El {
    el().w_full().h(1.0).fill(line()).my(4.0)
}

// ── rows ──────────────────────────────────────────────────────────────

/// Label column plus any control filling the rest of the row.
pub fn control_row(name: &str, control: El) -> El {
    row()
        .w_full()
        .min_h(ROW_H)
        .gap(COL_GAP)
        .center_y()
        .child(label_col(name))
        .child(col().grow(1.0).shrink().min_w(0.0).child(control))
}

/// A read-only fact: muted label, value on the right. `None`-like values
/// read "—".
pub fn info_row(name: &str, v: impl Into<String>) -> El {
    let v: String = v.into();
    let v = if v.is_empty() { "—".to_string() } else { v };
    row()
        .w_full()
        .min_h(20.0)
        .gap(COL_GAP)
        .center_y()
        .child(text(name.to_string()).font(BODY).color(muted()))
        .child(el().grow(1.0))
        .child(
            text(v)
                .font(NUM)
                .color(txt())
                .max_lines(1)
                .shrink()
                .min_w(0.0),
        )
}

/// A setting with a title and a small switch on the right edge. The
/// optional caption is its hover help (like Photoshop's panels, the rail
/// shows no explanatory text).
pub fn switch_row(
    k: &Kit,
    key: &str,
    title: &str,
    caption: Option<&str>,
    on: bool,
    toggle: impl Fn(&mut State) + 'static,
) -> El {
    let mut title_el = value(title.to_string())
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .max_lines(1);
    let mut sw = Switch::new(on)
        .label(title.to_string())
        .hide_label()
        .control_size(ControlSize::Mini)
        .on_toggle(toggle)
        .build(k)
        .key(key.to_string());
    if let Some(t) = caption {
        title_el = title_el.help(t.to_string());
        sw = sw.help(t.to_string());
    }
    row()
        .key(format!("row-{key}"))
        .w_full()
        .min_h(ROW_H)
        .gap(12.0)
        .center_y()
        .child(title_el)
        .child(sw)
}

// ── segmented ─────────────────────────────────────────────────────────

/// One option of a [`Segmented`] control.
pub struct Seg {
    pub name: String,
    pub help: Option<String>,
    pub disabled: bool,
    /// An icon before the name.
    pub icon: Option<&'static rune::Icon>,
    /// Amber while picked (a warning-like state, such as Before).
    pub accent: bool,
}

impl From<&str> for Seg {
    fn from(name: &str) -> Seg {
        Seg {
            name: name.to_string(),
            help: None,
            disabled: false,
            icon: None,
            accent: false,
        }
    }
}

type OnPick = Rc<dyn Fn(&mut State, usize)>;

/// A compact (24 pt) segmented control: 2–5 equal segments.
pub struct Segmented {
    key: String,
    segs: Vec<Seg>,
    current: Option<usize>,
    pick: OnPick,
    /// Segments as wide as their names (a tool bar), not equal and filling.
    hug: bool,
}

impl Segmented {
    pub fn new(
        key: impl Into<String>,
        names: &[&str],
        current: Option<usize>,
        pick: impl Fn(&mut State, usize) + 'static,
    ) -> Segmented {
        Segmented {
            key: key.into(),
            segs: names.iter().map(|n| Seg::from(*n)).collect(),
            current,
            pick: Rc::new(pick),
            hug: false,
        }
    }

    /// An icon before segment `i`'s name.
    pub fn icon(mut self, i: usize, ic: &'static rune::Icon) -> Self {
        if let Some(s) = self.segs.get_mut(i) {
            s.icon = Some(ic);
        }
        self
    }

    /// Segment `i` shows amber while picked.
    pub fn accent(mut self, i: usize) -> Self {
        if let Some(s) = self.segs.get_mut(i) {
            s.accent = true;
        }
        self
    }

    /// Segments sized to their names (for a tool bar).
    pub fn hug(mut self) -> Self {
        self.hug = true;
        self
    }

    /// A tooltip for segment `i`.
    pub fn help(mut self, i: usize, t: impl Into<String>) -> Self {
        if let Some(s) = self.segs.get_mut(i) {
            s.help = Some(t.into());
        }
        self
    }

    /// Greys out segment `i` (not pickable).
    pub fn disabled(mut self, i: usize, d: bool) -> Self {
        if let Some(s) = self.segs.get_mut(i) {
            s.disabled = d;
        }
        self
    }

    pub fn build(self) -> El {
        let mut g = row()
            .key(self.key.clone())
            .role("radiogroup")
            .h(CONTROL_H)
            .gap(2.0)
            .padding(2.0)
            .radius(6.0)
            .fill(well())
            .border(1.0, well_line());
        if !self.hug {
            g = g.w_full();
        }
        for (i, seg) in self.segs.into_iter().enumerate() {
            let on = self.current == Some(i);
            let amber = on && seg.accent;
            let ink = if seg.disabled {
                c(0x5d636e)
            } else if amber {
                c(0xf3d68a)
            } else if on {
                txt()
            } else {
                muted()
            };
            let mut b = row()
                .key(format!("{}-{i}", self.key))
                .role("radio")
                .label(seg.name.clone())
                .h_full()
                .radius(4.0)
                .gap(5.0)
                .center()
                .fill(if amber {
                    c(0x463c26)
                } else if on {
                    c(0x2e333d)
                } else {
                    well()
                });
            b = if self.hug {
                b.px(10.0)
            } else {
                b.grow(1.0).shrink().min_w(0.0)
            };
            if let Some(ic) = seg.icon {
                b = b.child(icon(ic, 12.0).color(ink));
            }
            let font = if on && self.hug {
                TextStyle::new(12.0, 600.0)
            } else {
                BODY
            };
            b = b.child(text(seg.name).font(font).color(ink).max_lines(1));
            if let Some(h) = seg.help {
                b = b.help(h);
            }
            if !seg.disabled {
                let pick = self.pick.clone();
                b = b
                    .focusable(true)
                    .cursor(Cursor::Pointer)
                    .hover(if amber {
                        c(0x5a4e2a)
                    } else if on {
                        c(0x343a45)
                    } else {
                        c(0x20242c)
                    })
                    .on_press(move |s: &mut State| pick(s, i));
            }
            g = g.child(b);
        }
        g
    }
}

/// Label column plus a compact segmented control.
pub fn segmented_row(name: &str, seg: Segmented) -> El {
    control_row(name, seg.build())
}

// ── pill ──────────────────────────────────────────────────────────────

/// A small neutral pill ("2 changes").
pub fn pill(t: impl Into<String>) -> El {
    row()
        .px(8.0)
        .h(18.0)
        .radius(9.0)
        .center()
        .fill(c(0x262b35))
        .child(
            text(t.into())
                .font(TextStyle::new(11.0, 600.0))
                .color(c(0xc9cdd4))
                .max_lines(1),
        )
}

// ── select ────────────────────────────────────────────────────────────

/// The compact popup button a select row shows: the current value and ▾.
pub fn select_button(key: impl Into<String>, current: &str, open: bool) -> El {
    row()
        .key(key.into())
        .role("button")
        .label(current.to_string())
        .focusable(true)
        .w_full()
        .h(CONTROL_H)
        .pl(8.0)
        .pr(6.0)
        .gap(6.0)
        .radius(5.0)
        .center_y()
        .fill(if open { hover() } else { raised() })
        .border(1.0, well_line())
        .hover(hover())
        .cursor(Cursor::Pointer)
        .child(
            text(current.to_string())
                .font(BODY)
                .color(txt())
                .max_lines(1)
                .grow(1.0)
                .shrink()
                .min_w(0.0),
        )
        .child(icon(&icons::CHEVRON, 12.0).color(muted()))
}

/// One option of a select menu: its name and a one-line description.
pub struct Opt {
    pub name: String,
    pub hint: Option<String>,
}

impl Opt {
    pub fn new(name: impl Into<String>, hint: Option<&str>) -> Opt {
        Opt {
            name: name.into(),
            hint: hint.map(str::to_string),
        }
    }
}

/// A menu row: check mark, name, description.
fn menu_item(key: String, o: &Opt, on: bool) -> El {
    row()
        .key(key)
        .role("menuitemradio")
        .label(o.name.clone())
        .focusable(true)
        .w_full()
        .px(6.0)
        .py(5.0)
        .gap(6.0)
        .radius(5.0)
        .hover(hover())
        .cursor(Cursor::Pointer)
        .child(
            text(if on { "✓" } else { "" })
                .font(BODY)
                .color(txt())
                .w(10.0)
                .self_start(),
        )
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(1.0)
                .child(value(o.name.clone()).w_full().wrap())
                .children(
                    o.hint
                        .as_ref()
                        .map(|h| text(h.clone()).font(CAPTION).color(muted()).w_full().wrap()),
                ),
        )
}

/// A select row: label column plus a popup button with the current value;
/// its menu lists the options with their descriptions, and the current
/// option's description is the button's hover help. `open` keys `State::open`.
#[allow(clippy::too_many_arguments)]
pub fn select_row(
    s: &State,
    k: &Kit,
    layer: &mut Vec<El>,
    key: &'static str,
    name: &str,
    opts: &[Opt],
    current: usize,
    pick: impl Fn(&mut State, usize, &mut Tx) + 'static,
) -> El {
    let open = s.open == Some(key);
    let shown = opts.get(current).map(|o| o.name.as_str()).unwrap_or("—");
    let mut trigger = select_button(format!("{key}-trigger"), shown, open)
        .on_press(move |s: &mut State| s.open = if s.open == Some(key) { None } else { Some(key) });
    if let Some(h) = opts.get(current).and_then(|o| o.hint.clone()) {
        trigger = trigger.help(h);
    }
    let pick = Rc::new(pick);
    let mut menu = col().w_full().gap(1.0).padding(2.0);
    for (i, o) in opts.iter().enumerate() {
        let pick = pick.clone();
        menu = menu.child(
            menu_item(format!("{key}-opt-{i}"), o, i == current).on_press(
                move |s: &mut State, tx: &mut Tx| {
                    s.open = None;
                    pick(s, i, tx);
                },
            ),
        );
    }
    let pop = Popover::new(key)
        .trigger(trigger)
        .placement(Placement::BottomEnd)
        .width(INNER - 30.0)
        .child(menu)
        .open(open)
        .on_close(|s: &mut State| s.open = None)
        .build(k, layer);
    control_row(name, pop)
}

// ── slider ────────────────────────────────────────────────────────────

const HIT_H: f32 = 18.0;
const KNOB: f32 = 11.0;
const BAR: f32 = 2.0;

/// Grid shares for `[a, b, c]` fractions (×2 so f32 rounding never leaves
/// travel undistributed, as the kit's slider does).
fn shares(f: &[f32]) -> Vec<GridTrack> {
    f.iter()
        .map(|v| GridTrack::new(0.0, v.max(0.0) * 2.0))
        .collect()
}

/// The track: a 2 pt line, a fill from the origin (the center mark for
/// bipolar sliders) to the knob, and a small round knob.
fn track_visual(frac: f32, origin: Option<f32>, bipolar: bool) -> El {
    let frac = frac.clamp(0.0, 1.0);
    let o = origin.unwrap_or(0.0).clamp(0.0, 1.0);
    let (lo, hi) = if frac < o { (frac, o) } else { (o, frac) };
    let bar_y = (HIT_H - BAR) * 0.5;
    let inset = KNOB * 0.5;
    let mut v = el()
        .w_full()
        .shrink()
        .min_w(KNOB)
        .h(HIT_H)
        .grid_columns(&[
            GridTrack::new(0.0, frac * 2.0),
            GridTrack::fixed(KNOB),
            GridTrack::new(0.0, (1.0 - frac).max(0.0) * 2.0),
        ])
        .child(
            el().key("track")
                .grid_place(0, 3, 0, 1)
                .mx(inset)
                .h(BAR)
                .mt(bar_y)
                .radius(1.0)
                .fill(track())
                .a11y_hidden(),
        );
    if bipolar {
        v = v.child(
            el().grid_place(0, 3, 0, 1)
                .px(inset)
                .h(HIT_H)
                .grid_columns(&shares(&[o, 1.0 - o]))
                .child(
                    el().grid_place(1, 1, 0, 1)
                        .w(1.0)
                        .h(8.0)
                        .mt((HIT_H - 8.0) * 0.5)
                        .fill(c(0x4a505c)),
                )
                .a11y_hidden(),
        );
    }
    if hi - lo > 0.0005 {
        v = v.child(
            el().grid_place(0, 3, 0, 1)
                .px(inset)
                .h(HIT_H)
                .grid_columns(&shares(&[lo, hi - lo, 1.0 - hi]))
                .child(
                    el().key("fill")
                        .grid_place(1, 1, 0, 1)
                        .h(BAR)
                        .mt(bar_y)
                        .fill(track_fill()),
                )
                .a11y_hidden(),
        );
    }
    v.child(
        el().key("knob")
            .grid_place(1, 1, 0, 1)
            .size(KNOB, KNOB)
            .mt((HIT_H - KNOB) * 0.5)
            .radius(KNOB * 0.5)
            .fill(knob())
            .border(1.0, knob_line())
            .a11y_hidden(),
    )
}

/// Decimals a value with this step shows.
pub fn decimals(step: f32) -> usize {
    if step < 0.1 {
        2
    } else if step < 1.0 {
        1
    } else {
        0
    }
}

/// "+1.45 EV", "25", "−3°": a slider value with its unit.
pub fn fmt_value(v: f32, step: f32, unit: &str, signed: bool) -> String {
    let d = decimals(step);
    let zero = format!("{:.d$}", v.abs()) == format!("{:.d$}", 0.0);
    let n = if zero {
        format!("{:.d$}", 0.0)
    } else if signed {
        format!("{v:+.d$}")
    } else {
        format!("{v:.d$}")
    }
    // A typographic minus, as wide as the plus.
    .replacen('-', "\u{2212}", 1);
    if unit.is_empty() {
        n
    } else if unit == "%" || unit == "°" {
        format!("{n}{unit}")
    } else {
        format!("{n} {unit}")
    }
}

type OnChange = Rc<dyn Fn(&mut State, f32, bool)>;

/// One slider row: label column, a thin track, an editable value on the
/// right. Double-click the label to reset to the default. Bipolar sliders
/// fill from their center mark.
pub struct SliderRow {
    key: String,
    name: String,
    value: f32,
    range: std::ops::RangeInclusive<f32>,
    step: f32,
    unit: &'static str,
    shown: Option<String>,
    default: Option<f32>,
    bipolar: bool,
    help: Option<String>,
    swatch: Option<Color>,
    ends: Option<(String, String, String)>,
    stacked: bool,
    on: OnChange,
}

impl SliderRow {
    pub fn new(
        key: impl Into<String>,
        name: impl Into<String>,
        value: f32,
        range: std::ops::RangeInclusive<f32>,
        on: impl Fn(&mut State, f32, bool) + 'static,
    ) -> SliderRow {
        SliderRow {
            key: key.into(),
            name: name.into(),
            value,
            range,
            step: 1.0,
            unit: "",
            shown: None,
            default: None,
            bipolar: false,
            help: None,
            swatch: None,
            ends: None,
            stacked: false,
            on: Rc::new(on),
        }
    }

    pub fn step(mut self, step: f32) -> Self {
        self.step = step;
        self
    }

    /// The unit shown after the number (and in the edit field).
    pub fn unit(mut self, unit: &'static str) -> Self {
        self.unit = unit;
        self
    }

    /// Replaces the value text (e.g. "Off" at zero).
    pub fn shown(mut self, t: impl Into<String>) -> Self {
        self.shown = Some(t.into());
        self
    }

    /// Double-clicking the label resets to `d`.
    pub fn default(mut self, d: f32) -> Self {
        self.default = Some(d);
        self
    }

    /// Fills from the default (the center mark) instead of the left end;
    /// values read signed.
    pub fn bipolar(mut self) -> Self {
        self.bipolar = true;
        self
    }

    /// A tooltip on the label (the full name when the label is short).
    pub fn help(mut self, t: impl Into<String>) -> Self {
        self.help = Some(t.into());
        self
    }

    /// A small color dot before the label (ink channels).
    pub fn swatch(mut self, color: Color) -> Self {
        self.swatch = Some(color);
        self
    }

    /// Tiny muted captions under the track: left end, middle, right end.
    pub fn ends(
        mut self,
        l: impl Into<String>,
        mid: impl Into<String>,
        r: impl Into<String>,
    ) -> Self {
        self.ends = Some((l.into(), mid.into(), r.into()));
        self
    }

    /// The label on its own line above the track, for a name too long for
    /// the label column (it would be cut off there).
    pub fn stacked(mut self) -> Self {
        self.stacked = true;
        self
    }

    pub fn build(self, s: &State, k: &Kit) -> El {
        let (lo, hi) = (*self.range.start(), *self.range.end());
        let span = (hi - lo).max(f32::EPSILON);
        let frac = (self.value - lo) / span;
        let origin = if self.bipolar {
            Some(((self.default.unwrap_or(0.0) - lo) / span).clamp(0.0, 1.0))
        } else {
            Some(0.0)
        };
        let signed = self.bipolar && lo < 0.0;
        let shown = self
            .shown
            .clone()
            .unwrap_or_else(|| fmt_value(self.value, self.step, self.unit, signed));

        // Label column (double-click resets).
        let mut name = row().key(format!("{}-label", self.key)).w(LABEL_W);
        if self.stacked {
            name = row().key(format!("{}-label", self.key)).w_full();
        }
        let mut name = name
            .h(if self.stacked { ROW_H - 8.0 } else { ROW_H })
            .gap(6.0)
            .center_y()
            .children(self.swatch.map(|col| {
                el().size(8.0, 8.0)
                    .radius(4.0)
                    .fill(col)
                    .border(1.0, c(0x4a505c))
            }))
            .child(
                text(self.name.clone())
                    .font(BODY)
                    .color(muted())
                    .max_lines(1)
                    .shrink()
                    .min_w(0.0),
            );
        let help = match (&self.help, self.default) {
            (Some(h), Some(_)) => Some(format!("{h} · double-click to reset")),
            (Some(h), None) => Some(h.clone()),
            (None, Some(_)) => Some("Double-click to reset".to_string()),
            (None, None) => None,
        };
        if let Some(h) = help {
            name = name.help(h);
        }
        if let Some(d) = self.default {
            let on = self.on.clone();
            name = name.on_double_press(move |s: &mut State| on(s, d, true));
        }

        // The track (headless slider over our own visual).
        let on = self.on.clone();
        let slider = rune_kit::headless::Slider::new(self.key.clone(), self.value)
            .range(self.range.clone())
            .step(self.step)
            .knob_size(KNOB)
            .label(self.name.clone())
            .value_text(shown.clone())
            .content(track_visual(frac, origin, self.bipolar))
            .on_change(move |s: &mut State, v, done| on(s, v, done));
        let mut track_el = slider.build().grow(1.0).shrink().min_w(0.0);
        // Double-click the slider, like its label, to reset (Photoshop).
        if let Some(d) = self.default {
            let on = self.on.clone();
            track_el = track_el.on_double_press(move |s: &mut State| on(s, d, true));
        }

        // The value: text that turns into a field on click.
        let edit_key = format!("{}-edit", self.key);
        let editing = s.value_edit.as_deref() == Some(self.key.as_str());
        let value_el = if editing {
            let on = self.on.clone();
            let (lo2, hi2) = (lo, hi);
            NumberField::new(&s.value_field)
                .label(self.name.clone())
                .range(lo as f64..=hi as f64)
                .step(self.step as f64)
                .decimals(decimals(self.step) as u8)
                .suffix(self.unit)
                .text_style(NUM)
                .height(20.0)
                .width(Some(VALUE_W))
                .select_all_on_focus(true)
                .on_edit(|s: &mut State| &mut s.value_field)
                .on_commit(move |s: &mut State, v| {
                    if let Some(v) = v {
                        on(s, (v as f32).clamp(lo2, hi2), true);
                    }
                    s.value_edit = None;
                })
                .on_focus_change(|s: &mut State, focused, _| {
                    if !focused {
                        s.value_edit = None;
                    }
                })
                .build(k)
                .key(edit_key)
        } else {
            let key = self.key.clone();
            let v = self.value;
            row()
                .key(format!("{}-value", self.key))
                .w(VALUE_W)
                .h(20.0)
                .px(3.0)
                .radius(3.0)
                .justify_end()
                .center_y()
                .cursor(Cursor::Text)
                .hover(raised())
                .help("Click to type a value".to_string())
                .child(text(shown).font(NUM).color(txt()).max_lines(1))
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    s.value_edit = Some(key.clone());
                    s.value_field = NumberFieldState::new(Some(v as f64));
                    tx.focus(format!("{key}-edit"), false);
                })
        };

        let line = row()
            .key(format!("{}-row", self.key))
            .w_full()
            .h(if self.ends.is_some() {
                ROW_H - 6.0
            } else {
                ROW_H
            })
            .gap(COL_GAP)
            .center_y();
        let (line, above) = if self.stacked {
            (line.child(track_el).child(value_el), Some(name))
        } else {
            (line.child(name).child(track_el).child(value_el), None)
        };
        let line = match above {
            Some(name) => col().w_full().child(name).child(line),
            None => line,
        };
        match self.ends {
            None => line,
            Some((l, m, r)) => {
                let cap = |t: String| text(t).font(TINY).color(muted()).max_lines(1);
                col().w_full().child(line).child(
                    row()
                        .w_full()
                        .child(el().w(LABEL_W + COL_GAP))
                        .child(
                            row()
                                .grow(1.0)
                                .shrink()
                                .min_w(0.0)
                                .child(cap(l))
                                .child(el().grow(1.0))
                                .child(cap(m))
                                .child(el().grow(1.0))
                                .child(cap(r)),
                        )
                        .child(el().w(VALUE_W + COL_GAP)),
                )
            }
        }
    }
}

// ── money fields ──────────────────────────────────────────────────────

/// A money amount as a money field shows it: the symbol right before the
/// number, at least two decimals ("$3.00", "$0.06"), up to `max_dec` when
/// the amount needs them ("$0.065").
pub fn money_text(cur: &str, v: f64, max_dec: u8) -> String {
    let max_dec = max_dec.max(2) as usize;
    let mut t = format!("{v:.max_dec$}");
    while t.contains('.') && t.len() > t.find('.').unwrap_or(0) + 3 && t.ends_with('0') {
        t.pop();
    }
    format!("{cur}{t}")
}

/// The number in a money field's text (the symbol, spaces and thousands
/// commas ignored).
pub fn money_parse(cur: &str, text: &str) -> Option<f64> {
    let t = text.trim();
    let t = t.strip_prefix(cur).unwrap_or(t).trim().replace(',', "");
    let t = t.strip_prefix('$').unwrap_or(&t).trim();
    if t.is_empty() {
        return None;
    }
    t.parse::<f64>().ok().filter(|v| v.is_finite())
}

/// The number field codec of a money field ([`money_text`]): typing "3"
/// commits as "$3.00".
#[derive(Debug, Clone)]
pub struct MoneyCodec {
    pub cur: String,
    pub max_dec: u8,
    pub min: f64,
    pub max: f64,
    pub step: f64,
}

impl MoneyCodec {
    fn fmt(&self, v: f64) -> String {
        let k = 10f64.powi(self.max_dec as i32);
        money_text(
            &self.cur,
            (v.clamp(self.min, self.max) * k).round() / k,
            self.max_dec,
        )
    }
}

impl rune_kit::NumberFieldCodec for MoneyCodec {
    fn parse_draft(&self, text: &str) -> rune_kit::CodecDraft {
        let t = text.trim();
        let bare = t.strip_prefix(self.cur.as_str()).unwrap_or(t).trim();
        if bare.is_empty() {
            return rune_kit::CodecDraft::Empty;
        }
        if bare == "."
            || bare.ends_with('.') && money_parse(&self.cur, bare.trim_end_matches('.')).is_some()
        {
            return rune_kit::CodecDraft::Intermediate;
        }
        match money_parse(&self.cur, t) {
            Some(v) if (self.min..=self.max).contains(&v) => {
                rune_kit::CodecDraft::Valid(self.fmt(v))
            }
            _ => rune_kit::CodecDraft::Invalid,
        }
    }

    fn commit(&self, text: &str, previous: Option<&str>) -> Option<String> {
        match money_parse(&self.cur, text) {
            Some(v) => Some(self.fmt(v)),
            None => previous.map(str::to_string),
        }
    }

    fn step(&self, current: Option<&str>, steps: i64) -> Option<String> {
        let v = current
            .and_then(|t| money_parse(&self.cur, t))
            .unwrap_or(0.0);
        Some(self.fmt(v + steps as f64 * self.step))
    }

    fn allow_empty(&self) -> bool {
        false
    }

    fn to_f64(&self, text: &str) -> Option<f64> {
        money_parse(&self.cur, text)
    }

    fn from_f64(&self, value: f64) -> Option<String> {
        Some(self.fmt(value))
    }
}

/// Show `v` in a money field (unless it's being typed in).
pub fn set_money(f: &mut rune_kit::NumberFieldState, cur: &str, v: f64, max_dec: u8) {
    if !f.is_focused() {
        f.set_value_formatted(Some(v), money_text(cur, v, max_dec));
    }
}

#[cfg(test)]
mod tests {
    use rune::{Env, Key, KeyEvent, Mods, Runtime};

    use crate::{State, view};

    #[test]
    fn money_fields_show_cents_right_after_the_symbol() {
        use super::{MoneyCodec, money_text};
        use rune_kit::NumberFieldCodec;
        assert_eq!(money_text("$", 3.0, 2), "$3.00");
        assert_eq!(money_text("$", 0.06, 4), "$0.06");
        assert_eq!(money_text("$", 0.065, 4), "$0.065");
        assert_eq!(money_text("€", 2.75, 2), "€2.75");
        let c = MoneyCodec {
            cur: "$".into(),
            max_dec: 2,
            min: 0.0,
            max: 1000.0,
            step: 0.25,
        };
        assert_eq!(c.commit("3", None).as_deref(), Some("$3.00"), "typing 3");
        assert_eq!(c.commit("$2.75", None).as_deref(), Some("$2.75"));
        assert_eq!(c.commit(" $ 6 ", None).as_deref(), Some("$6.00"));
        assert_eq!(c.commit("abc", Some("$3.00")).as_deref(), Some("$3.00"));
        assert_eq!(c.step(Some("$3.00"), 1).as_deref(), Some("$3.25"));
        assert_eq!(c.to_f64("$1,234.50"), Some(1234.5));
        assert_eq!(c.parse_draft("3."), rune_kit::CodecDraft::Intermediate);
        assert_eq!(c.parse_draft("x"), rune_kit::CodecDraft::Invalid);
    }

    /// The print panel with Ink volume open.
    fn app(ink: [i32; 4]) -> Runtime<State> {
        let mut s = State {
            preview_folded: true,
            collapsed: [true, false, true, true, true, true],
            ..State::default()
        };
        s.print.ink_volume = ink;
        let mut rt = Runtime::new(s, view::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.frame(0.0);
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
        rt
    }

    fn mid(rt: &Runtime<State>, key: &str) -> (f32, f32) {
        let r = rt
            .elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("no {key}"))
            .rect;
        (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0)
    }

    fn click(rt: &mut Runtime<State>, at: (f32, f32)) {
        rt.pointer_move(at.0, at.1);
        rt.pointer_down(at.0, at.1);
        rt.pointer_up(at.0, at.1);
        rt.frame(1.0 / 60.0);
    }

    fn type_enter(rt: &mut Runtime<State>, t: &str) {
        for ch in t.chars() {
            rt.key(KeyEvent {
                key: Key::Text(ch.to_string()),
                mods: Mods::default(),
            });
        }
        rt.key(KeyEvent {
            key: Key::Enter,
            mods: Mods::default(),
        });
        rt.frame(1.0 / 60.0);
    }

    #[test]
    fn typing_a_slider_value_sets_it() {
        let mut rt = app([0; 4]);
        let at = mid(&rt, "ink-1-value");
        click(&mut rt, at);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.value_edit.as_deref(), Some("ink-1"));
        type_enter(&mut rt, "20");
        assert_eq!(rt.state.print.ink_volume, [0, 20, 0, 0]);
        assert_eq!(rt.state.value_edit, None);
    }

    #[test]
    fn typed_values_clamp_to_the_range() {
        let mut rt = app([0; 4]);
        let at = mid(&rt, "ink-2-value");
        click(&mut rt, at);
        rt.frame(1.0 / 60.0);
        type_enter(&mut rt, "90");
        assert_eq!(rt.state.print.ink_volume[2], 50);
    }

    #[test]
    fn double_clicking_the_label_resets() {
        let mut rt = app([0, 15, 0, 0]);
        let at = mid(&rt, "ink-1-label");
        rt.pointer_move(at.0, at.1);
        rt.pointer_down(at.0, at.1);
        rt.pointer_up(at.0, at.1);
        rt.pointer_down(at.0, at.1);
        rt.pointer_up(at.0, at.1);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.print.ink_volume, [0; 4]);
    }

    #[test]
    fn double_clicking_the_slider_resets() {
        let mut rt = app([0, 15, 0, 0]);
        let at = mid(&rt, "ink-1");
        rt.pointer_move(at.0, at.1);
        rt.pointer_down(at.0, at.1);
        rt.pointer_up(at.0, at.1);
        rt.pointer_down(at.0, at.1);
        rt.pointer_up(at.0, at.1);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.print.ink_volume, [0; 4]);
    }

    #[test]
    fn total_moves_every_channel_and_keeps_their_differences() {
        let mut rt = app([0, 8, 0, -4]);
        let at = mid(&rt, "ink-total-value");
        click(&mut rt, at);
        rt.frame(1.0 / 60.0);
        type_enter(&mut rt, "10");
        // Average 1 → 10: every channel +9.
        assert_eq!(rt.state.print.ink_volume, [9, 17, 9, 5]);
    }

    #[test]
    fn signed_zero_reads_plain() {
        assert_eq!(super::fmt_value(0.0, 1.0, "%", true), "0%");
        assert_eq!(super::fmt_value(5.0, 5.0, "%", true), "+5%");
        assert_eq!(super::fmt_value(-0.004, 0.01, "EV", true), "0.00 EV");
        assert_eq!(super::fmt_value(1.45, 0.05, "EV", true), "+1.45 EV");
        assert_eq!(super::fmt_value(4.0, 1.0, "px", true), "+4 px");
        assert_eq!(super::fmt_value(-15.0, 5.0, "%", true), "\u{2212}15%");
    }
}
