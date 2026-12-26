//! "Which block's lines are straight?" after the two-way alignment strip.

use rune::tok::type_;
use rune::{Cursor, El, col, el, row, text};
use rune_kit::{Button, ButtonVariant, Dialog, Kit};

use crate::State;
use crate::view::{c, muted, txt};

pub fn dialog(s: &State, k: &Kit, layer: &mut Vec<El>) {
    let Some(pick) = s.align_pick else { return };
    let values = pick.values();
    let mut grid = col().w_full().gap(4.0);
    for chunk in values.chunks(11) {
        let mut r = row().w_full().gap(4.0);
        for &v in chunk {
            let on = pick.picked == Some(v);
            r = r.child(
                row()
                    .key(format!("align-pick-{v}"))
                    .role("radio")
                    .label(format!("Block {}", opendtf_protocol::pass::align_label(v)))
                    .focusable(true)
                    .grow(1.0)
                    .h(32.0)
                    .radius(6.0)
                    .center()
                    .border(1.0, c(if on { 0x4c8dff } else { 0x3a404c }))
                    .fill(c(if on { 0x1a2234 } else { 0x1d2027 }))
                    .hover(c(0x262b35))
                    .cursor(Cursor::Pointer)
                    .child(
                        text(opendtf_protocol::pass::align_label(v))
                            .font(type_::LABEL)
                            .color(txt()),
                    )
                    .on_press(move |s: &mut State| s.align_choose(v)),
            );
        }
        grid = grid.child(r);
    }
    let body = col()
        .w_full()
        .gap(12.0)
        .child(
            text(
                "Look closely, with a loupe or a zoomed phone photo. Pick the block where the \
                 top and bottom halves of the lines meet in one straight line.",
            )
            .font(type_::BODY)
            .color(txt())
            .w_full()
            .wrap(),
        )
        .child(grid)
        .child(
            text(format!(
                "Printed around your current value, {}. Between two blocks? Pick either: a \
                 second test around it can split the difference.",
                opendtf_protocol::pass::align_label(pick.current)
            ))
            .font(type_::LABEL)
            .color(muted())
            .w_full()
            .wrap(),
        );
    let mut set = Button::new(match pick.picked {
        Some(v) => format!(
            "Set {} to {}",
            pick.speed.label(),
            opendtf_protocol::pass::align_label(v)
        ),
        None => "Pick a block".to_string(),
    })
    .variant(ButtonVariant::Contrast);
    set = if pick.picked.is_some() {
        set.on_press(|s: &mut State| s.align_apply())
    } else {
        set.disabled(true)
    };
    let actions = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(el().grow(1.0))
        .child(
            Button::new("Not now")
                .variant(ButtonVariant::Ghost)
                .on_press(|s: &mut State| s.align_dismiss())
                .build(k)
                .key("align-not-now"),
        )
        .child(set.build(k).key("align-set"));
    Dialog::new("align-pick", "Which block's lines are straight?")
        .width(560.0)
        .fit()
        .body_padded(true)
        .open(true)
        .on_close(|s: &mut State| s.align_dismiss())
        .child(body)
        .footer(actions)
        .build(k, layer);
}
