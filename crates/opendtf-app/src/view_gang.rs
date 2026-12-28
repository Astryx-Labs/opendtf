//! Gang-sheet UI: the Arrange section's copies row, and the Copies, Step and
//! repeat and Auto-nest dialogs (see `gang.rs` for the layout math).

use rune::tok::type_;
use rune::{El, col, el, row, text};
use rune_kit::{
    Button, ButtonVariant, ControlSize, Dialog, Kit, NumberField, Progress, SegmentedControl,
    Slider, Switch,
};

use crate::State;
use crate::gang::{Mode, Order, Turns};
use crate::icons;
use crate::view::{c, kv, label, muted, txt, value};

fn warn(t: impl Into<String>) -> El {
    text(t.into())
        .font(type_::LABEL)
        .color(c(0xe5b94e))
        .w_full()
        .wrap()
}

fn note(t: impl Into<String>) -> El {
    text(t.into())
        .font(type_::LABEL)
        .color(muted())
        .w_full()
        .wrap()
}

fn copies_field(s: &State, k: &Kit, key: &str) -> El {
    NumberField::new(&s.gang.copies_field)
        .label("Copies")
        .range(1.0..=999.0)
        .step(1.0)
        .integer()
        .scrub(true)
        .text_style(crate::view_kit::NUM)
        .height(crate::view_kit::CONTROL_H)
        .on_edit(|s: &mut State| &mut s.gang.copies_field)
        .on_commit(|s: &mut State, v| {
            if let Some(v) = v {
                s.gang.copies = v.round().clamp(1.0, 999.0) as u32;
            }
            s.gang.copies_field.set_value(Some(s.gang.copies as f64));
        })
        .build(k)
        .w(64.0)
        .key(key.to_string())
}

/// Arrange: "Copies [n] Add copies", then Step and repeat… and Auto-nest….
pub fn arrange_rows(s: &State, k: &Kit) -> El {
    let n = s.gang.copies;
    let has = s.has_selection();
    let wide = |b: El| col().grow(1.0).shrink().min_w(0.0).child(b.w_full());
    let copies = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .key("copies-row")
        .child(crate::view_kit::label_col("Copies"))
        .child(if s.add_more_hint() {
            // The first-design hint points here: a soft outline.
            rune::el::el()
                .key("copies-outline")
                .radius(8.0)
                .padding(1.0)
                .border(2.0, crate::view::c(0x8cc3ff))
                .child(copies_field(s, k, "copies-field"))
        } else {
            copies_field(s, k, "copies-field")
        })
        .child(wide(
            Button::new("Add copies")
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Small)
                .leading_with(|col| rune::icon(&icons::COPIES, 14.0).color(col))
                .disabled(!has)
                .help(format!(
                    "Add {n} copies of the selection, across the film and then down, {} apart (one undo step)",
                    s.fmt_len(s.spacing_mm)
                ))
                .on_press(|s: &mut State| {
                    let n = s.gang.copies;
                    s.add_copies(n)
                })
                .build(k)
                .key("copies-add"),
        ));
    let more = row()
        .w_full()
        .gap(8.0)
        .key("gang-row")
        .child(wide(
            Button::new("Step and repeat…")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .leading_with(|col| rune::icon(&icons::STEP_REPEAT, 14.0).color(col))
                .disabled(!has)
                .help(
                    "Copies of the selection in a grid: rows × columns, gaps, stagger".to_string(),
                )
                .on_press(|s: &mut State| s.open_step_repeat())
                .build(k)
                .key("step-repeat-open"),
        ))
        .child(wide(
            Button::new("Auto-nest…")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .leading_with(|col| rune::icon(&icons::NEST_SHAPES, 14.0).color(col))
                .disabled(s.items.len() < 2)
                .help(
                    "Pack every item onto the least film: boxes or shape-aware, with rotation"
                        .to_string(),
                )
                .on_press(|s: &mut State| s.gang.nest_open = true)
                .build(k)
                .key("nest-open"),
        ));
    col().w_full().gap(8.0).child(copies).child(more)
}

/// Whichever gang-sheet dialog is up.
pub fn dialogs(s: &State, k: &Kit, layer: &mut Vec<El>) {
    if s.gang.copies_open {
        copies_dialog(s, k, layer);
    } else if s.gang.step_open {
        step_dialog(s, k, layer);
    } else if s.gang.nest_open {
        nest_dialog(s, k, layer);
    }
}

fn footer(k: &Kit, close: fn(&mut State), close_label: &str, go: Button, key: &str) -> El {
    row()
        .w_full()
        .px(16.0)
        .py(12.0)
        .gap(8.0)
        .justify_end()
        .child(
            Button::new(close_label)
                .variant(ButtonVariant::Ghost)
                .on_press(move |s: &mut State| close(s))
                .build(k)
                .key(format!("{key}-cancel")),
        )
        .child(
            go.variant(ButtonVariant::Contrast)
                .build(k)
                .key(format!("{key}-go")),
        )
}

fn copies_dialog(s: &State, k: &Kit, layer: &mut Vec<El>) {
    let n = s.gang.copies;
    let items = s.selection.len();
    let body = col()
        .w_full()
        .gap(10.0)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(value("Copies").grow(1.0))
                .child(copies_field(s, k, "copies-dialog-field")),
        )
        .child(note(format!(
            "{} {} the selection; they flow across the film (up to {}), then down, {} apart. ⌘D still makes one.",
            if items == 1 { "Each copy is" } else { "Each copy is all" },
            if items == 1 { "of".to_string() } else { format!("{items} items of") },
            s.fmt_len(s.gang_width()),
            s.fmt_len(s.spacing_mm)
        )));
    let go = Button::new(format!(
        "Add {n} {}",
        if n == 1 { "copy" } else { "copies" }
    ))
    .disabled(!s.has_selection())
    .on_press(|s: &mut State| {
        let n = s.gang.copies;
        s.add_copies(n);
        s.gang.copies_open = false;
    });
    Dialog::new("copies", "Copies")
        .description("Duplicate the selection several times at once.")
        .width(420.0)
        .fit()
        .body_padded(true)
        .open(true)
        .on_close(|s: &mut State| s.gang.copies_open = false)
        .child(body)
        .footer(footer(
            k,
            |s| s.gang.copies_open = false,
            "Cancel",
            go,
            "copies",
        ))
        .build(k, layer);
}

fn step_field(s: &State, k: &Kit, i: usize, name: &'static str, unit: bool) -> El {
    let mut f = NumberField::new(&s.gang.step_fields[i])
        .label(name)
        .prefix(name)
        .scrub(true)
        .on_edit(move |s: &mut State| &mut s.gang.step_fields[i])
        .on_commit(move |s: &mut State, v| s.commit_step_field(i, v));
    f = if unit {
        f.suffix(s.unit())
            .range(0.0..=1000.0)
            .step(if s.inch { 0.05 } else { 1.0 })
            .decimals(if s.inch { 2 } else { 1 })
    } else {
        f.range(1.0..=500.0).step(1.0).integer()
    };
    col()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .child(f.build(k).w_full().key(format!("step-field-{i}")))
}

/// A to-scale sketch of the grid on the film.
fn step_sketch(s: &State, g: &crate::gang::Grid, b: [f32; 4]) -> El {
    let width = s.gang_width();
    let (top, bottom) = (b[1], b[1] + g.length_mm);
    let span = (bottom - top).max(1.0);
    let room_w = 368.0;
    let z = (room_w / width.max(1.0)).min(140.0 / span);
    let mut film = el()
        .key("step-sketch")
        .size(width * z, span * z)
        .fill(c(0x2a2d34))
        .border(1.0, c(0x3a3f4a));
    for (n, p) in g.cells.iter().enumerate().take(600) {
        let over = p[0] + b[2] > width + 1e-3;
        film = film.child(
            el().absolute(p[0] * z, (p[1] - top) * z)
                .size((b[2] * z).max(1.0), (b[3] * z).max(1.0))
                .fill(if n == 0 {
                    c(0x4c8dff)
                } else if over {
                    c(0xe05a5a).alpha(0.7)
                } else {
                    c(0x4c8dff).alpha(0.45)
                })
                .inert(),
        );
    }
    row().w_full().justify_center().child(film)
}

fn step_dialog(s: &State, k: &Kit, layer: &mut Vec<El>) {
    let (Some(g), Some(b)) = (s.step_grid(), s.selection_bounds()) else {
        return;
    };
    let p = s.gang.step;
    let fill = Switch::new(p.fill)
        .label("Fill the width")
        .on_toggle(|s: &mut State| {
            s.gang.step.fill = !s.gang.step.fill;
            if !s.gang.step.fill
                && let Some(g) = s.step_grid()
            {
                s.gang.step.cols = g.cols;
            }
            s.sync_step_fields();
        })
        .build(k)
        .key("step-fill");
    let cols = if p.fill {
        col()
            .grow(1.0)
            .shrink()
            .min_w(0.0)
            .child(kv("Columns", format!("{} (fills the width)", g.cols)))
    } else {
        step_field(s, k, 1, "Columns", false)
    };
    let mut body = col()
        .w_full()
        .gap(10.0)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(step_field(s, k, 0, "Rows", false))
                .child(cols),
        )
        .child(fill)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .child(step_field(s, k, 2, "Column gap", true))
                .child(step_field(s, k, 3, "Row gap", true)),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(step_field(s, k, 4, "Stagger", true))
                .child(
                    note("Every other row shifts right by this much (a brick pattern).").grow(1.0),
                ),
        )
        .child(step_sketch(s, &g, b))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .key("step-summary")
                .child(value(format!(
                    "{} × {} · {} {}",
                    g.rows,
                    g.cols,
                    g.copies(),
                    if g.copies() == 1 { "copy" } else { "copies" }
                )))
                .child(el().grow(1.0))
                .child(label(format!("{} of film", s.fmt_len(g.length_mm)))),
        );
    if !g.fits {
        body = body.child(warn(format!(
            "Too wide: the grid runs past the printable width ({}). Use fewer columns or smaller gaps.",
            s.fmt_len(s.gang_width())
        )));
    }
    let go = Button::new(format!("Add {} copies", g.copies()))
        .disabled(!g.fits || g.copies() == 0)
        .on_press(|s: &mut State| {
            s.apply_step_repeat();
        });
    Dialog::new("step-repeat", "Step and repeat")
        .description("Copies of the selection in a grid, starting where it sits.")
        .width(420.0)
        .fit()
        .body_padded(true)
        .open(true)
        .on_close(|s: &mut State| s.gang.step_open = false)
        .child(body)
        .footer(footer(
            k,
            |s| s.gang.step_open = false,
            "Cancel",
            go,
            "step",
        ))
        .build(k, layer);
}

fn nest_dialog(s: &State, k: &Kit, layer: &mut Vec<El>) {
    let running = s.gang.running.as_ref();
    let busy = running.is_some();
    let shapes = s.gang.mode == Mode::Shapes;
    let mode = SegmentedControl::new(&["Fast (boxes)", "Shape-aware"], Some(shapes as usize))
        .help(0, "MaxRects on each item's bounding box: instant")
        .help(
            1,
            "Uses each item's transparency so irregular art interlocks (slower)",
        )
        .on_pick(|s: &mut State, i, _| {
            s.gang.mode = if i == 1 { Mode::Shapes } else { Mode::Boxes }
        })
        .width(None)
        .build(k)
        .key("nest-mode");
    let turns: Vec<&str> = Turns::ALL.iter().map(|t| t.name()).collect();
    let rot = SegmentedControl::new(&turns, Turns::ALL.iter().position(|t| *t == s.gang.turns))
        .help(0, "Keep every item as it is")
        .help(1, "Items may turn a quarter turn")
        .help(2, "Any quarter turn, 180° too (shapes interlock that way)")
        .on_pick(|s: &mut State, i, _| s.gang.turns = Turns::ALL[i])
        .width(None)
        .build(k)
        .key("nest-turns");
    let orders: Vec<&str> = Order::ALL.iter().map(|o| o.name()).collect();
    let order = SegmentedControl::new(&orders, Order::ALL.iter().position(|o| *o == s.gang.order))
        .help(0, "Try every order and keep the shortest")
        .help(1, "Largest area first")
        .help(2, "Tallest first")
        .help(3, "Widest first")
        .on_pick(|s: &mut State, i, _| s.gang.order = Order::ALL[i])
        .width(None)
        .build(k)
        .key("nest-order");
    let mut body = col()
        .w_full()
        .gap(10.0)
        .child(label("Packer"))
        .child(mode)
        .child(label("Rotation"))
        .child(rot)
        .child(label("Order"))
        .child(order)
        .child(kv("Gap between items", s.fmt_len(s.spacing_mm)))
        .child(
            Slider::new("nest-gap", s.spacing_mm)
                .range(0.0..=20.0)
                .step(1.0)
                .label("Gap")
                .hide_label()
                .on_change(|s: &mut State, v, _| s.spacing_mm = v.round())
                .build(k)
                .w_full(),
        )
        .child(note(format!(
            "Every item on the sheet is packed within {} ({}), never overlapping, with the gap between. One undo step.",
            s.fmt_len(s.gang_width()),
            if s.gang_width() < s.roll_mm - 0.5 { "the printable width" } else { "the roll width" }
        )));
    if let Some(r) = running {
        body = body.child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .key("nest-progress")
                .child(
                    col().grow(1.0).child(
                        Progress::new(Some(r.fraction()))
                            .label("Nesting")
                            .show_value()
                            .build(k),
                    ),
                )
                .child(
                    Button::new("Stop")
                        .variant(ButtonVariant::Ghost)
                        .on_press(|s: &mut State| s.cancel_nest())
                        .build(k)
                        .key("nest-stop"),
                ),
        );
    }
    if let Some(t) = &s.gang.last {
        body = body.child(
            text(t.clone())
                .font(type_::BODY)
                .color(txt())
                .w_full()
                .wrap()
                .key("nest-result"),
        );
    }
    let go = Button::new(if busy {
        "Nesting…".to_string()
    } else {
        format!("Nest {} items", s.items.len())
    })
    .disabled(busy || s.items.len() < 2)
    .on_press(|s: &mut State| s.auto_nest());
    Dialog::new("auto-nest", "Auto-nest")
        .description("Pack the sheet onto as little film as possible.")
        .width(440.0)
        .fit()
        .body_padded(true)
        .open(true)
        .on_close(|s: &mut State| {
            s.cancel_nest();
            s.gang.nest_open = false;
        })
        .child(body)
        .footer(footer(
            k,
            |s| {
                s.cancel_nest();
                s.gang.nest_open = false;
            },
            "Close",
            go,
            "nest",
        ))
        .build(k, layer);
}
