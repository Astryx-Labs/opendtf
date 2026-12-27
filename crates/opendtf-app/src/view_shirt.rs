//! Shirt sizes on screen: the options bar's Shirt size ▾ menu, its preview
//! on the canvas, the One copy per size dialog and Settings › Media & layout › Shirt sizes.
//! The model and the edits are in `shirt.rs`.

use rune::{Cursor, El, FocusGroupAxis, TextStyle, Tx, col, el, icon, row, text};
use rune_kit::{
    Button, ButtonVariant, Checkbox, ControlSize, Dialog, IconButton, IconButtonVariant, Kit,
    Link as LinkButton, NumberField, Placement, Popover, TextInput,
};

use crate::prefs::Page;
use crate::shirt::{self, MENU, ShirtSizes, short_label};
use crate::view::{QUICK_TIP, c, muted, txt};
use crate::view_kit::{self, BODY, CAPTION, GROUP, Segmented};
use crate::view_prefs::card;
use crate::{State, icons};

fn amber() -> rune::Color {
    c(0xf0b35a)
}
fn line() -> rune::Color {
    c(0x2c313b)
}
fn error_text() -> rune::Color {
    c(0xffb3a8)
}

// ── the options bar's menu ────────────────────────────────────────────

/// "Shirt size ▾" and its menu (enabled with something selected).
pub fn shirt_button(s: &State, k: &Kit, layer: &mut Vec<El>, compact: bool) -> El {
    let has = s.has_selection();
    let open = s.open == Some(MENU);
    let col_ = if has { txt() } else { muted() };
    let mut trigger = row()
        .key("bar-shirt-open")
        .role("button")
        .label("Shirt size")
        .focusable(has)
        .h(view_kit::CONTROL_H)
        .px(if compact { 6.0 } else { 8.0 })
        .gap(6.0)
        .radius(6.0)
        .center_y()
        .border(1.0, if open { c(0x5aa9ff) } else { line() })
        .fill(if open { c(0x1f2a3a) } else { c(0x1d2027) })
        .child(icon(&icons::SHIRT, 14.0).color(col_))
        .children((!compact).then(|| text("Shirt size").font(BODY).color(col_).max_lines(1)))
        .child(icon(&icons::CHEVRON, 11.0).color(muted()))
        .help(if has {
            "Fit the selection to a shirt size's largest print area".to_string()
        } else {
            "Select a design to fit it to a shirt size".to_string()
        })
        .help_delay(QUICK_TIP);
    if has {
        trigger = trigger
            .cursor(Cursor::Pointer)
            .hover(view_kit::hover())
            .on_press(|s: &mut State, tx: &mut Tx| {
                s.toggle_shirt_menu();
                if s.open == Some(MENU) {
                    let g = s.shirt.tab;
                    if s.shirt_sizes().get(g, 0).is_some() {
                        tx.focus(format!("shirt-chip-{g}-0"), false);
                    }
                }
            });
    }
    Popover::new(MENU)
        .trigger(trigger)
        .placement(Placement::BottomStart)
        .width(360.0)
        .child(menu_body(s, k))
        .open(open && has)
        .on_close(|s: &mut State| s.close_shirt_menu())
        .build(k, layer)
}

fn menu_body(s: &State, k: &Kit) -> El {
    let sizes = s.shirt_sizes();
    let tab = s.shirt.tab.min(sizes.groups.len().saturating_sub(1));
    let mut body = col().key("shirt-menu").w_full().gap(10.0).padding(4.0);
    if sizes.groups.len() > 1 {
        let names: Vec<&str> = sizes.groups.iter().map(|g| g.name.as_str()).collect();
        body = body.child(
            Segmented::new("shirt-tabs", &names, Some(tab), |s: &mut State, i| {
                s.shirt.tab = i;
                s.shirt.hover = None;
            })
            .build(),
        );
    }
    let group = sizes.groups.get(tab);
    let chips: Vec<El> = group
        .map(|gr| {
            gr.sizes
                .iter()
                .enumerate()
                .map(|(si, z)| chip(s, tab, si, &gr.name, z))
                .collect()
        })
        .unwrap_or_default();
    if chips.is_empty() {
        body = body.child(
            text("No sizes yet. Add some in Edit sizes…")
                .font(CAPTION)
                .color(muted())
                .w_full()
                .wrap(),
        );
    } else {
        let mut grid = col()
            .key("shirt-chips")
            .role("group")
            .label(format!("{} sizes", group.map_or("", |g| g.name.as_str())))
            .focus_group()
            .focus_group_axis(FocusGroupAxis::Both)
            .on_focus_group_move(|s: &mut State, mv: rune::FocusGroupMove, _: &mut Tx| {
                s.shirt.hover = mv.key.as_deref().and_then(parse_chip);
            })
            .w_full()
            .gap(6.0);
        let mut it = chips.into_iter().peekable();
        while it.peek().is_some() {
            let mut r = row().w_full().gap(6.0);
            for _ in 0..4 {
                match it.next() {
                    Some(c_) => r = r.child(c_),
                    None => r = r.child(el().grow(1.0).flex_basis(0.0)),
                }
            }
            grid = grid.child(r);
        }
        body = body.child(grid);
    }
    // The canvas shows what the hovered size does; the menu says how.
    let hint = match None::<String> {
        Some(p) => p,
        None => "Fits the selected design inside the size's largest print area and keeps its \
                 proportions. Hover a size to preview it on the sheet."
            .to_string(),
    };
    body = body.child(
        text(hint)
            .font(CAPTION)
            .color(muted())
            .w_full()
            .wrap()
            .key("shirt-menu-hint"),
    );
    let order = if s.can_order_sizes() {
        LinkButton::new("One copy per size…")
            .on_press(|s: &mut State| s.open_size_order())
            .build(k)
            .key("shirt-order-open")
    } else {
        text("One copy per size…")
            .font(BODY)
            .color(muted())
            .key("shirt-order-open")
            .help("Select one design for One copy per size".to_string())
            .help_delay(QUICK_TIP)
    };
    body.child(
        row()
            .w_full()
            .center_y()
            .child(order)
            .child(el().grow(1.0))
            .child(
                LinkButton::new("Edit sizes…")
                    .on_press(|s: &mut State| {
                        s.close_shirt_menu();
                        s.open_prefs();
                        s.prefs_open_page(Page::ShirtSizes);
                    })
                    .build(k)
                    .key("shirt-edit-sizes"),
            ),
    )
}

/// "shirt-chip-0-2" → (0, 2).
fn parse_chip(key: &str) -> Option<(usize, usize)> {
    let rest = key.strip_prefix("shirt-chip-")?;
    let (g, s) = rest.split_once('-')?;
    Some((g.parse().ok()?, s.parse().ok()?))
}

fn chip(s: &State, g: usize, si: usize, group: &str, z: &shirt::ShirtSize) -> El {
    let on = s.shirt.hover == Some((g, si));
    col()
        .key(format!("shirt-chip-{g}-{si}"))
        .role("button")
        .label(s.chip_label(z))
        .focusable(true)
        .grow(1.0)
        .flex_basis(0.0)
        .min_w(0.0)
        .py(6.0)
        .gap(2.0)
        .radius(7.0)
        .center()
        .fill(if on { c(0x2a2416) } else { c(0x16181d) })
        .border(2.0, if on { amber() } else { line() })
        .cursor(Cursor::Pointer)
        .child(
            text(short_label(group, &z.name))
                .font(TextStyle::new(12.0, 600.0))
                .color(txt())
                .max_lines(1),
        )
        .child(
            text(s.chip_dims(z))
                .font(TextStyle::new(10.5, 400.0))
                .color(muted())
                .max_lines(1),
        )
        .on_hover_change(move |s: &mut State, inside: bool, _: &mut Tx| {
            if inside {
                s.shirt.hover = Some((g, si));
            } else if s.shirt.hover == Some((g, si)) {
                s.shirt.hover = None;
            }
        })
        .on_press(move |s: &mut State| s.apply_shirt_size(g, si))
        // Return picks it too (Space does on any button).
        .on_key_preview(move |s: &mut State, ev: &rune::KeyEvent, _: &mut Tx| {
            if ev.key == rune::Key::Enter {
                s.apply_shirt_size(g, si);
                true
            } else {
                false
            }
        })
}

/// The hovered size on the canvas: its maximum box (dashed) at each
/// selected item's top-left, and what the design becomes.
pub fn canvas_overlay(s: &State) -> Vec<El> {
    let Some(p) = s.shirt_preview() else {
        return Vec::new();
    };
    let z = s.zoom;
    let mut out: Vec<El> = p
        .boxes
        .iter()
        .enumerate()
        .map(|(n, b)| {
            el().key(format!("shirt-preview-box-{n}"))
                .absolute(b[0] * z, b[1] * z)
                .size(b[2] * z, b[3] * z)
                .border(1.5, amber())
                .border_dash(6.0, 4.0)
                .inert()
        })
        .collect();
    if let Some(b) = p.boxes.last() {
        out.push(
            row()
                .key("shirt-preview-label")
                .absolute(b[0] * z + 4.0, (b[1] + b[3]) * z + 4.0)
                .px(8.0)
                .py(3.0)
                .radius(5.0)
                .fill(c(0x0e1013).alpha(0.88))
                .child(text(p.label).font(CAPTION).color(c(0xf3d9a8)).max_lines(1))
                .inert(),
        );
    }
    out
}

// ── One copy per size… ────────────────────────────────────────────────

pub fn order_dialog(s: &State, k: &Kit, layer: &mut Vec<El>) {
    if !s.shirt.order_open {
        return;
    }
    let Some(src) = s.primary() else { return };
    let it = &s.items[src];
    let name = shirt::design_name(&it.name, s.shirt_sizes());
    let head = |t: &str, w: Option<f32>| {
        let e = text(t.to_uppercase()).font(GROUP).color(muted());
        match w {
            Some(w) => e.w(w),
            None => e.grow(1.0),
        }
    };
    let mut rows = col().w_full().gap(2.0).child(
        row()
            .w_full()
            .px(6.0)
            .pb(4.0)
            .child(head("Size", Some(130.0)))
            .child(head("Copy size", Some(150.0)))
            .child(head("Quantity", None)),
    );
    for (g, si, z) in s.shirt_sizes().all() {
        let q = s.shirt.qty(g, si);
        let size = s
            .shirt_copy_size(src, z)
            .map_or(String::new(), |[w, h]| s.fmt_pair(w, h));
        let step = |sign: &str, d: i32, enabled: bool| {
            let what = if d < 0 { "Fewer" } else { "More" };
            Button::new(sign.to_string())
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Small)
                .disabled(!enabled)
                .help(format!("{what} {}", z.name))
                .on_press(move |s: &mut State| s.step_order_qty(g, si, d))
                .build(k)
                .w(28.0)
                .label(format!("{what} {}", z.name))
                .key(format!(
                    "order-{}-{g}-{si}",
                    if d < 0 { "minus" } else { "plus" }
                ))
        };
        rows = rows.child(
            row()
                .key(format!("order-row-{g}-{si}"))
                .w_full()
                .px(6.0)
                .py(3.0)
                .radius(6.0)
                .center_y()
                .fill(if q > 0 {
                    c(0x23304a)
                } else {
                    c(0x16181d).alpha(0.0)
                })
                .child(
                    text(z.name.clone())
                        .font(BODY)
                        .color(txt())
                        .w(130.0)
                        .max_lines(1),
                )
                .child(
                    text(size)
                        .font(view_kit::NUM)
                        .color(if q > 0 { txt() } else { muted() })
                        .w(150.0)
                        .max_lines(1),
                )
                .child(
                    row()
                        .gap(6.0)
                        .center_y()
                        .child(step("−", -1, q > 0))
                        .child(
                            text(q.to_string())
                                .font(view_kit::NUM)
                                .color(txt())
                                .w(24.0)
                                .center()
                                .key(format!("order-qty-{g}-{si}")),
                        )
                        .child(step("+", 1, q < 99)),
                ),
        );
    }
    let (n, kinds) = s.order_totals();
    let summary = if n == 0 {
        "No copies yet: set a quantity for each size.".to_string()
    } else {
        format!(
            "{n} {} in {kinds} {}",
            if n == 1 { "copy" } else { "copies" },
            if kinds == 1 { "size" } else { "sizes" }
        )
    };
    let nest = s.prefs.prefs.size_order_nest;
    let side = col()
        .w(250.0)
        .gap(12.0)
        .child(
            col()
                .w_full()
                .padding(12.0)
                .gap(4.0)
                .radius(9.0)
                .fill(c(0x1d2027))
                .border(1.0, c(0x24282f))
                .child(
                    text("This order")
                        .font(TextStyle::new(12.0, 600.0))
                        .color(txt()),
                )
                .child(text(summary).font(BODY).color(txt()).key("order-summary"))
                .child(
                    text(if nest {
                        "Added to the sheet, then auto-nested."
                    } else {
                        "Added below the sheet's designs."
                    })
                    .font(CAPTION)
                    .color(muted())
                    .w_full()
                    .wrap(),
                ),
        )
        .child(
            text(format!(
                "Each copy is the largest that fits its size's print area, with {name}'s \
                 proportions and edits. Sizes with the same print area give the same copy \
                 size. Copies are named after their size, e.g. \u{201c}{name} · Adult L\u{201d}."
            ))
            .font(CAPTION)
            .color(muted())
            .w_full()
            .wrap(),
        )
        .child(
            Checkbox::new(nest)
                .label("Auto-nest after adding")
                .on_toggle(|s: &mut State| s.toggle_order_nest())
                .build(k)
                .key("order-nest"),
        )
        .child(
            text(
                "With Auto-nest set to boxes, adding and nesting are one undo step; a \
                 shape-aware nest is a second step.",
            )
            .font(CAPTION)
            .color(muted())
            .w_full()
            .wrap(),
        );
    let body = row()
        .w_full()
        .gap(20.0)
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .max_h(460.0)
                .min_h(0.0)
                .scroll(rune::ScrollSpec {
                    stick_bottom: false,
                })
                .child(rows),
        )
        .child(side);
    let footer = row()
        .w_full()
        .px(16.0)
        .py(12.0)
        .gap(8.0)
        .justify_end()
        .child(
            Button::new("Cancel")
                .variant(ButtonVariant::Ghost)
                .on_press(|s: &mut State| s.close_size_order())
                .build(k)
                .key("order-cancel"),
        )
        .child(
            Button::new(format!(
                "Add {n} {}",
                if n == 1 { "copy" } else { "copies" }
            ))
            .variant(ButtonVariant::Contrast)
            .disabled(n == 0)
            .on_press(|s: &mut State| s.add_size_copies())
            .build(k)
            .key("order-add"),
        );
    Dialog::new("size-order", "One copy per shirt size")
        .description(format!(
            "{name} · {} now · each copy fits its size's largest print area",
            s.fmt_pair(it.w_mm, it.h_mm())
        ))
        .width(760.0)
        .fit()
        .body_padded(true)
        .open(true)
        .on_close(|s: &mut State| s.close_size_order())
        .child(body)
        .footer(footer)
        .build(k, layer);
}

// ── Settings › Media & layout › Shirt sizes ────────────────────────────────────────────

fn value_field(s: &State, k: &Kit, g: usize, si: usize, j: usize, changed: bool) -> El {
    let fs = s.shirt.fields.get(g).and_then(|r| r.get(si));
    let Some(f) = fs.map(|f| &f[j]) else {
        return el().w(92.0);
    };
    let what = if j == 0 { "Max width" } else { "Max height" };
    let name = s
        .shirt_sizes()
        .get(g, si)
        .map_or(String::new(), |z| z.name.clone());
    let default = {
        let z = s.shirt_sizes();
        z.groups
            .get(g)
            .zip(z.get(g, si))
            .and_then(|(gr, sz)| ShirtSizes::builtin(&gr.name, &sz.name))
            .map(|d| if j == 0 { d.w_mm } else { d.h_mm })
    };
    let field = NumberField::new(f)
        .label(format!(
            "{name} {what}, {}",
            if s.inch { "inches" } else { "millimeters" }
        ))
        .suffix(s.unit())
        .range(0.0..=100_000.0)
        .step(if s.inch { 0.25 } else { 5.0 })
        .decimals(if s.inch { 2 } else { 0 })
        .text_style(view_kit::NUM)
        .height(view_kit::CONTROL_H)
        .on_edit(move |s: &mut State| s.shirt.field(g, si, j))
        .on_commit(move |s: &mut State, v| s.commit_shirt_value(g, si, j, v))
        .build(k)
        .w_full();
    let mut wrap = el()
        .key(format!("shirt-val-{g}-{si}-{j}"))
        .w(92.0)
        .radius(6.0)
        .padding(1.0)
        .border(
            1.5,
            if changed {
                amber()
            } else {
                c(0x000000).alpha(0.0)
            },
        )
        .child(field);
    if let Some(d) = default {
        let help = if changed {
            format!(
                "Changed (default {}) · double-click to reset",
                if s.inch {
                    format!("{} in", shirt::trim_num(d / 25.4, 2))
                } else {
                    format!("{d:.0} mm")
                }
            )
        } else {
            "Built-in value · double-click to reset".to_string()
        };
        wrap = wrap
            .help(help)
            .help_delay(QUICK_TIP)
            // The field takes the presses, so the double-click is watched
            // here (a press anywhere reaches this observer).
            .on_any_press(
                move |s: &mut State, b: rune::PointerButton, p: rune::PointerEvent, _: &mut Tx| {
                    let inside = p.x >= 0.0 && p.y >= 0.0 && p.x <= p.w && p.y <= p.h;
                    if b == rune::PointerButton::Primary && inside {
                        s.shirt_value_pressed(g, si, j);
                    }
                },
            );
    }
    wrap
}

fn group_card(s: &State, k: &Kit, g: usize) -> El {
    let z = s.shirt_sizes();
    let gr = &z.groups[g];
    let head_label = |t: &str, w: Option<f32>| {
        let e = text(t.to_uppercase()).font(GROUP).color(muted());
        match w {
            Some(w) => e.w(w),
            None => e.grow(1.0),
        }
    };
    let name_input = TextInput::new(
        s.shirt
            .group_names
            .get(g)
            .unwrap_or(&rune::TextEdit::new(&gr.name)),
    )
    .label(format!("{} group name", gr.name))
    .on_edit(move |s: &mut State| s.shirt.group_name(g))
    .on_change(move |s: &mut State, _: &mut Tx| s.shirt_group_renamed(g))
    .width(None)
    .build(k)
    .w_full()
    .key(format!("shirt-group-name-{g}"));
    let title = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(col().grow(1.0).shrink().min_w(0.0).child(name_input))
        .child(
            IconButton::new(&icons::TRASH)
                .variant(IconButtonVariant::Ghost)
                .help(format!("Remove the {} group", gr.name))
                .size_px(24.0, 24.0)
                .on_press(move |s: &mut State| s.remove_shirt_group(g))
                .build(k)
                .help_delay(QUICK_TIP)
                .key(format!("shirt-group-remove-{g}")),
        );
    let mut rows = vec![
        row()
            .w_full()
            .px(14.0)
            .pt(10.0)
            .pb(2.0)
            .gap(6.0)
            .child(head_label("Size", None))
            .child(head_label("Max W", Some(92.0)))
            .child(head_label("Max H", Some(92.0)))
            .child(el().w(24.0)),
    ];
    let mut list = col().w_full().px(14.0).gap(4.0);
    for (si, sz) in gr.sizes.iter().enumerate() {
        let changed = z.changed(g, si);
        let fallback = rune::TextEdit::new(&sz.name);
        let name = TextInput::new(
            s.shirt
                .names
                .get(g)
                .and_then(|r| r.get(si))
                .unwrap_or(&fallback),
        )
        .label(format!("Size name ({})", sz.name))
        .on_edit(move |s: &mut State| s.shirt.name(g, si))
        .on_change(move |s: &mut State, _: &mut Tx| s.shirt_name_changed(g, si))
        .width(None)
        .build(k)
        .w_full()
        .key(format!("shirt-name-{g}-{si}"));
        list = list.child(
            row()
                .key(format!("shirt-row-{g}-{si}"))
                .w_full()
                .gap(6.0)
                .center_y()
                .child(col().grow(1.0).shrink().min_w(NAME_MIN_W).child(name))
                .child(value_field(s, k, g, si, 0, changed[0]))
                .child(value_field(s, k, g, si, 1, changed[1]))
                .child(
                    IconButton::new(&icons::CLOSE)
                        .variant(IconButtonVariant::Ghost)
                        .help(format!("Remove {}", sz.name))
                        .size_px(24.0, 24.0)
                        .on_press(move |s: &mut State| s.remove_shirt_size(g, si))
                        .build(k)
                        .help_delay(QUICK_TIP)
                        .key(format!("shirt-remove-{g}-{si}")),
                ),
        );
    }
    if gr.sizes.is_empty() {
        list = list.child(
            text("No sizes in this group yet.")
                .font(CAPTION)
                .color(muted())
                .py(4.0),
        );
    }
    rows.push(
        list.pb(6.0).child(
            row().w_full().pt(6.0).child(
                LinkButton::new("+ Add size")
                    .on_press(move |s: &mut State| s.add_shirt_size(g))
                    .build(k)
                    .key(format!("shirt-add-size-{g}")),
            ),
        ),
    );
    // The card's own rows, without the hairlines `card` puts between rows.
    card(Some(title), vec![col().w_full().pb(8.0).children(rows)]).key(format!("shirt-group-{g}"))
}

/// The Shirt sizes page.
/// The size-name column's narrowest width: "Adult 4X", "Youth XS" in full.
const NAME_MIN_W: f32 = 150.0;

pub fn page(s: &State, k: &Kit) -> Vec<El> {
    let z = s.shirt_sizes();
    let n = z.groups.len();
    let mut out = Vec::new();
    // Two groups a row: the Settings page is wide enough for both with the
    // size names in full (the name column never shrinks below them).
    const PER_ROW: usize = 2;
    let mut g = 0;
    while g < n {
        let mut r = row().w_full().gap(14.0);
        for j in 0..PER_ROW {
            r = r.child(
                col()
                    .grow(1.0)
                    .flex_basis(0.0)
                    .min_w(0.0)
                    .children((g + j < n).then(|| group_card(s, k, g + j))),
            );
        }
        out.push(r);
        g += PER_ROW;
    }
    let changed: Vec<String> = z
        .all()
        .filter(|(g, si, _)| z.changed(*g, *si) != [false, false])
        .map(|(_, _, sz)| sz.name.clone())
        .collect();
    let at_defaults = z.is_default();
    let status = if at_defaults {
        "The built-in sizes. Double-click a changed value to reset it.".to_string()
    } else if changed.is_empty() {
        "Your own groups and sizes. Reset to defaults brings back the built-in ones.".to_string()
    } else {
        let list = if changed.len() <= 3 {
            changed.join(", ")
        } else {
            format!("{} sizes", changed.len())
        };
        format!("{list} changed from the default. Double-click a value to reset it.")
    };
    let mut reset = Button::new("Reset to defaults")
        .variant(ButtonVariant::Outline)
        .control_size(ControlSize::Small)
        .leading_with(|col| icon(&icons::RESET, 13.0).color(col))
        .disabled(at_defaults);
    if at_defaults {
        reset = reset.help("Already the built-in sizes");
    } else {
        reset = reset.on_press(|s: &mut State| s.reset_shirt_sizes());
    }
    out.push(
        row()
            .w_full()
            .gap(12.0)
            .center_y()
            .child(
                Button::new("+ Add group")
                    .variant(ButtonVariant::Outline)
                    .control_size(ControlSize::Small)
                    .help("A group of your own: Toddler, Hoodie, Tote…")
                    .on_press(|s: &mut State| s.add_shirt_group())
                    .build(k)
                    .key("shirt-add-group"),
            )
            .child(
                row()
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0)
                    .gap(8.0)
                    .center_y()
                    .children(
                        (!changed.is_empty())
                            .then(|| el().size(8.0, 8.0).radius(4.0).fill(amber())),
                    )
                    .child(
                        text(status)
                            .font(BODY)
                            .color(muted())
                            .w_full()
                            .wrap()
                            .key("shirt-status"),
                    ),
            )
            .child(reset.build(k).key("shirt-reset")),
    );
    if let Some(e) = &s.shirt.error {
        out.push(
            text(e.clone())
                .font(CAPTION)
                .color(error_text())
                .w_full()
                .wrap()
                .key("shirt-error"),
        );
    }
    out.push(
        text(format!(
            "Sizes are in {}, as Settings › General › Units sets. Up to 60 in (1524 mm). A \
             chip shows a size's name without its group's name (Adult L → L).",
            if s.inch { "inches" } else { "millimeters" }
        ))
        .font(CAPTION)
        .color(muted())
        .w_full()
        .wrap(),
    );
    out
}

#[cfg(test)]
mod layout_tests {
    use crate::{Item, State, Tool};
    use rune::{Env, Runtime};

    fn app(window: (f32, f32), f: impl FnOnce(&mut State)) -> Runtime<State> {
        let mut s = State::default();
        let img = image::RgbaImage::from_pixel(600, 859, image::Rgba([200, 30, 30, 255]));
        let mut it = Item::new("tiger.png", img, 6.0 * 25.4);
        it.x_mm = 10.0;
        it.y_mm = 10.0;
        s.items.push(it);
        s.select(Some(0));
        s.tool = Tool::Select;
        f(&mut s);
        let mut rt = Runtime::new(s, crate::view::view, window, Env::new(true, 1.0));
        for _ in 0..40 {
            rt.frame(1.0 / 60.0);
        }
        rt
    }

    fn rect(rt: &Runtime<State>, key: &str) -> Option<[f32; 4]> {
        rt.elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(key))
            .map(|e| e.rect)
    }

    /// Every control of the Select bar inside the window and not cut off.
    fn assert_bar_fits(w: f32) {
        let rt = app((w, 900.0), |_| {});
        let bar = rect(&rt, "options-bar").expect("the options bar");
        for key in [
            "bar-field-0",
            "bar-field-3",
            "bar-shirt-open",
            "bar-rotate",
            "bar-flip-h",
            "bar-flip-v",
            "bar-forward",
        ] {
            let r = rect(&rt, key).unwrap_or_else(|| panic!("at {w}: no {key}"));
            assert!(r[2] > 10.0, "at {w}: {key} squeezed to {r:?}");
            assert!(
                r[0] + r[2] <= bar[0] + bar[2] - 8.0 + 0.5,
                "at {w}: {key} ends at {} past the bar ({})",
                r[0] + r[2],
                bar[0] + bar[2]
            );
        }
        // No text in the bar clipped by its box.
        let els = rt.elements();
        let path = els
            .iter()
            .find(|e| e.key.as_deref() == Some("options-bar"))
            .unwrap()
            .path
            .clone();
        for e in els
            .iter()
            .filter(|e| !e.exiting && e.path.starts_with(&path))
        {
            if let (Some(t), Some([tw, _])) = (&e.text, e.text_size) {
                assert!(
                    tw <= e.rect[2] + 1.0,
                    "at {w}: {t:?} is {tw} wide in a {} box",
                    e.rect[2]
                );
                assert!(
                    e.rect[0] + e.rect[2] <= w + 0.5,
                    "at {w}: {t:?} past the window"
                );
            }
        }
    }

    #[test]
    fn the_select_bar_fits_at_1024() {
        assert_bar_fits(1024.0);
    }

    #[test]
    fn the_select_bar_fits_at_1280() {
        assert_bar_fits(1280.0);
    }

    #[test]
    fn the_select_bar_fits_at_1440() {
        assert_bar_fits(1440.0);
        // Wide enough for the alignment icons inline.
        let rt = app((1440.0, 900.0), |_| {});
        assert!(rect(&rt, "bar-align-0").is_some());
        assert!(rect(&rt, "bar-align-open").is_none());
    }

    #[test]
    fn narrow_windows_fold_alignment_into_a_menu() {
        let mut rt = app((1024.0, 900.0), |_| {});
        assert!(rect(&rt, "bar-align-0").is_none());
        let r = rect(&rt, "bar-align-open").expect("Align ▾");
        let (x, y) = (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        for _ in 0..10 {
            rt.frame(1.0 / 60.0);
        }
        assert!(
            rect(&rt, "bar-align-0").is_some(),
            "the menu has the alignments"
        );
        assert!(rect(&rt, "bar-dist-h").is_some());
    }

    #[test]
    fn the_select_bar_fits_a_small_laptop_window() {
        assert_bar_fits(860.0);
        assert_eq!(
            crate::view_options::select_fit(860.0),
            crate::view_options::Fit::Narrow
        );
        assert_eq!(
            crate::view_options::select_fit(1024.0),
            crate::view_options::Fit::Medium
        );
        assert_eq!(
            crate::view_options::select_fit(1280.0),
            crate::view_options::Fit::Wide
        );
    }

    #[test]
    fn the_menu_opens_previews_on_hover_and_applies_on_click() {
        let mut rt = app((1440.0, 900.0), |_| {});
        let click = |rt: &mut Runtime<State>, key: &str| {
            let r = rect(rt, key).unwrap_or_else(|| panic!("no {key}"));
            let (x, y) = (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            for _ in 0..10 {
                rt.frame(1.0 / 60.0);
            }
        };
        click(&mut rt, "bar-shirt-open");
        assert_eq!(rt.state.open, Some(crate::shirt::MENU));
        let chip = rect(&rt, "shirt-chip-0-2").expect("the Adult L chip");
        rt.pointer_move(chip[0] + chip[2] / 2.0, chip[1] + chip[3] / 2.0);
        for _ in 0..5 {
            rt.frame(1.0 / 60.0);
        }
        assert_eq!(rt.state.shirt.hover, Some((0, 2)));
        assert!(rect(&rt, "shirt-preview-box-0").is_some());
        assert!(rect(&rt, "shirt-preview-label").is_some());
        let label = rt
            .elements()
            .into_iter()
            .find(|e| e.label.as_deref() == Some("Adult L, up to 10.5 by 12.5 inches"));
        assert!(label.is_some(), "the chip's accessible label");
        click(&mut rt, "shirt-chip-0-2");
        assert!(rt.state.open.is_none());
        assert!((rt.state.items[0].h_mm() / 25.4 - 12.5).abs() < 0.02);
        assert!(rect(&rt, "shirt-preview-box-0").is_none());
    }

    fn click_n(rt: &mut Runtime<State>, key: &str, times: usize) {
        let mut r = rect(rt, key).unwrap_or_else(|| panic!("no {key}"));
        // Below the Settings page's visible part (shirt sizes sit under
        // Media & layout now): scroll it into view first.
        for _ in 0..40 {
            if r[1] + r[3] < 780.0 {
                break;
            }
            rt.invalidate();
            rt.frame(1.0 / 60.0);
            rt.pointer_move(700.0, 300.0);
            rt.wheel(700.0, 300.0, -120.0);
            for _ in 0..10 {
                rt.frame(1.0 / 60.0);
            }
            r = rect(rt, key).unwrap_or_else(|| panic!("no {key}"));
        }
        let (x, y) = (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
        rt.pointer_move(x, y);
        for _ in 0..times {
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
        }
        for _ in 0..10 {
            rt.frame(1.0 / 60.0);
        }
    }

    #[test]
    fn the_order_dialog_counts_and_adds_copies() {
        let mut rt = app((1440.0, 900.0), |s| s.prefs.prefs.size_order_nest = false);
        click_n(&mut rt, "bar-shirt-open", 1);
        click_n(&mut rt, "shirt-order-open", 1);
        assert!(rt.state.shirt.order_open);
        assert!(
            rect(&rt, "order-row-1-4").is_some(),
            "every size of every group"
        );
        for _ in 0..3 {
            click_n(&mut rt, "order-plus-0-2", 1);
        }
        click_n(&mut rt, "order-plus-1-0", 1);
        click_n(&mut rt, "order-plus-1-0", 1);
        click_n(&mut rt, "order-minus-1-0", 1);
        assert_eq!(rt.state.order_totals(), (4, 2));
        let summary = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("order-summary"))
            .and_then(|e| e.text);
        assert_eq!(summary.as_deref(), Some("4 copies in 2 sizes"));
        click_n(&mut rt, "order-add", 1);
        assert!(!rt.state.shirt.order_open);
        assert_eq!(rt.state.items.len(), 5);
        assert_eq!(
            rt.state
                .items
                .iter()
                .filter(|i| i.name == "tiger · Youth XS")
                .count(),
            1
        );
    }

    #[test]
    fn several_selected_disable_one_copy_per_size() {
        let mut rt = app((1440.0, 900.0), |s| {
            let img = image::RgbaImage::from_pixel(100, 100, image::Rgba([0, 0, 0, 255]));
            let mut b = Item::new("b.png", img, 50.0);
            b.x_mm = 200.0;
            s.items.push(b);
            s.set_selection(vec![0, 1]);
        });
        click_n(&mut rt, "bar-shirt-open", 1);
        click_n(&mut rt, "shirt-order-open", 1);
        assert!(!rt.state.shirt.order_open);
    }

    #[test]
    fn double_clicking_a_changed_value_resets_it() {
        let mut rt = app((1440.0, 900.0), |s| {
            s.open_prefs();
            s.prefs_open_page(crate::prefs::Page::ShirtSizes);
            s.commit_shirt_value(1, 4, 0, Some(11.5));
        });
        assert_eq!(rt.state.shirt_sizes().changed(1, 4), [true, false]);
        // A single click only focuses the field.
        click_n(&mut rt, "shirt-val-1-4-0", 1);
        assert_eq!(rt.state.shirt_sizes().changed(1, 4), [true, false]);
        rt.pointer_move(5.0, 5.0);
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
        click_n(&mut rt, "shirt-val-1-4-0", 2);
        assert_eq!(rt.state.shirt_sizes().changed(1, 4), [false, false]);
        assert!(rt.state.shirt_sizes().is_default());
    }

    #[test]
    fn the_settings_page_adds_removes_and_resets() {
        let mut rt = app((1440.0, 900.0), |s| {
            s.open_prefs();
            s.prefs_open_page(crate::prefs::Page::ShirtSizes);
        });
        assert!(rect(&rt, "shirt-group-0").is_some() && rect(&rt, "shirt-group-1").is_some());
        click_n(&mut rt, "shirt-add-size-1", 1);
        assert_eq!(rt.state.shirt_sizes().groups[1].sizes.len(), 6);
        assert!(rect(&rt, "shirt-row-1-5").is_some());
        click_n(&mut rt, "shirt-remove-0-0", 1);
        assert_eq!(rt.state.shirt_sizes().groups[0].sizes[0].name, "Adult M");
        click_n(&mut rt, "shirt-add-group", 1);
        assert_eq!(rt.state.shirt_sizes().groups.len(), 3);
        assert!(rect(&rt, "shirt-group-2").is_some());
        click_n(&mut rt, "shirt-reset", 1);
        assert!(rt.state.shirt_sizes().is_default());
        assert!(rect(&rt, "shirt-group-2").is_none());
    }

    #[test]
    fn the_menu_works_from_the_keyboard() {
        use rune::{Key, KeyEvent, Mods};
        let mut rt = app((1440.0, 900.0), |_| {});
        let key = |rt: &mut Runtime<State>, k: Key| {
            rt.key(KeyEvent {
                key: k,
                mods: Mods::default(),
            });
            for _ in 0..5 {
                rt.frame(1.0 / 60.0);
            }
        };
        click_n(&mut rt, "bar-shirt-open", 1);
        // Focus is on the first chip: → → previews Adult L, Return applies it.
        key(&mut rt, Key::Right);
        key(&mut rt, Key::Right);
        assert_eq!(rt.state.shirt.hover, Some((0, 2)));
        key(&mut rt, Key::Enter);
        assert!((rt.state.items[0].h_mm() / 25.4 - 12.5).abs() < 0.02);
        assert!(rt.state.open.is_none());
    }
}
