//! "Which block has the cleanest edges?" after the white choke test strip.

use opendtf_rip::choke_sheet::{VALUES, label};
use rune::tok::type_;
use rune::{Cursor, El, col, el, row, text};
use rune_kit::{Button, ButtonVariant, Dialog, Kit};

use crate::State;
use crate::choke::value_text;
use crate::view::{c, muted, txt};

pub fn dialog(s: &State, k: &Kit, layer: &mut Vec<El>) {
    let Some(pick) = s.choke_pick else { return };
    let mut grid = row().w_full().gap(4.0);
    for &v in &VALUES {
        let on = pick.picked == Some(v);
        grid = grid.child(
            row()
                .key(format!("choke-pick-{v}"))
                .role("radio")
                .label(format!("Block {}", value_text(v)))
                .focusable(true)
                .grow(1.0)
                .h(32.0)
                .radius(6.0)
                .center()
                .border(1.0, c(if on { 0x4c8dff } else { 0x3a404c }))
                .fill(c(if on { 0x1a2234 } else { 0x1d2027 }))
                .hover(c(0x262b35))
                .cursor(Cursor::Pointer)
                .child(text(label(v)).font(type_::LABEL).color(txt()))
                .on_press(move |s: &mut State| s.choke_choose(v)),
        );
    }
    let check = rune_kit::Checkbox::new(pick.for_new_sheets)
        .label("Also use it for new sheets")
        .on_toggle(|s: &mut State| s.choke_toggle_new_sheets())
        .build(k)
        .key("choke-new-sheets");
    let body = col()
        .w_full()
        .gap(12.0)
        .child(
            text(
                "After pressing on a dark shirt: no white line around the colors, and no \
                 dark rim inside them. C is choke (white inside the color), S is spread \
                 (white outside it).",
            )
            .font(type_::BODY)
            .color(txt())
            .w_full()
            .wrap(),
        )
        .child(grid)
        .child(check)
        .child(
            text(format!(
                "This sheet printed at {}. Between two blocks? Pick either, or set any \
                 value with the Inflation slider in White.",
                value_text(pick.current)
            ))
            .font(type_::LABEL)
            .color(muted())
            .w_full()
            .wrap(),
        );
    let mut set = Button::new(match pick.picked {
        Some(v) => format!("Set inflation to {}", value_text(v)),
        None => "Pick a block".to_string(),
    })
    .variant(ButtonVariant::Contrast);
    set = if pick.picked.is_some() {
        set.on_press(|s: &mut State| s.choke_apply())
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
                .on_press(|s: &mut State| s.choke_dismiss())
                .build(k)
                .key("choke-not-now"),
        )
        .child(set.build(k).key("choke-set"));
    Dialog::new("choke-pick", "Which block has the cleanest edges?")
        .width(560.0)
        .fit()
        .body_padded(true)
        .open(true)
        .on_close(|s: &mut State| s.choke_dismiss())
        .child(body)
        .footer(actions)
        .build(k, layer);
}
