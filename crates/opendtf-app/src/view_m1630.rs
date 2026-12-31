//! Which M1630 is it? (board 45, 1b): the M1630 Pro and the original M1630
//! look the same over USB, so the user picks one of two cards with signs
//! they can check on the printer or its software. The same cards are in the
//! setup's Printers step, "Which printer is this?" when a printer connects,
//! and Settings › Printers › M1630 › Printer profile › Change…. No photos
//! until the owner sends them; no automatic warning (nothing read from the
//! printer tells them apart).

use opendtf_protocol::model::PrinterModel;
use rune::tok::type_;
use rune::{Cursor, El, col, el, row, text};

use crate::State;
use crate::view::{c, muted, txt};

/// The M1630 Pro's signs.
pub const PRO_SIGNS: [&str; 3] = [
    "An automatic film cutter at the exit",
    "Came with Colorbox \"M1630 Pro\"",
    "Holiday Mode and white ink circulation",
];

/// The original M1630's signs.
pub const ORIGINAL_SIGNS: [&str; 3] = [
    "No automatic cutter: you cut the film by hand",
    "Came with WellPrint",
    "Nameplate model like DTJ2024-A050",
];

/// Under the cards.
pub const HELP: &str = "Not sure? Look for a cutter at the film exit, or check the software that came with the printer.";

/// The question above the cards.
pub const QUESTION: &str = "Which M1630 is it?";

fn chip(m: PrinterModel) -> El {
    crate::view_prefs::status_chip(m.printer().status)
}

/// One card: a radio, the model and its status, its signs.
fn card(m: PrinterModel, on: bool, key: String, pick: fn(&mut State, PrinterModel)) -> El {
    let (name, signs) = match m {
        PrinterModel::Original => ("M1630", ORIGINAL_SIGNS),
        _ => ("M1630 Pro", PRO_SIGNS),
    };
    let ink = if on { txt() } else { muted() };
    let mut list = col().w_full().gap(4.0);
    for s in signs {
        list = list.child(
            row()
                .w_full()
                .gap(6.0)
                .child(text("•").font(crate::view_kit::CAPTION).color(ink))
                .child(
                    text(s)
                        .font(crate::view_kit::CAPTION)
                        .color(ink)
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .wrap(),
                ),
        );
    }
    col()
        .key(key)
        .role("radio")
        .label(name.to_string())
        .focusable(true)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .padding(12.0)
        .gap(8.0)
        .radius(9.0)
        .border(1.5, c(if on { 0x4c8dff } else { 0x3a404c }))
        .fill(c(if on { 0x1a2234 } else { 0x1d2027 }))
        .hover(c(0x262b35))
        .cursor(Cursor::Pointer)
        .child(
            row()
                .gap(8.0)
                .center_y()
                .child(el().size(14.0, 14.0).radius(7.0).border(
                    if on { 4.5 } else { 1.5 },
                    c(if on { 0x4c8dff } else { 0x6b7280 }),
                ))
                .child(text(name.to_string()).font(type_::LABEL).color(txt()))
                .child(chip(m)),
        )
        .child(list)
        .on_press(move |s: &mut State| pick(s, m))
}

/// The two cards side by side, `picked` marked; `key` prefixes their keys
/// (`<key>-m1630-pro`, `<key>-m1630`).
pub fn cards(key: &str, picked: Option<PrinterModel>, pick: fn(&mut State, PrinterModel)) -> El {
    row()
        .key(format!("{key}-cards"))
        .w_full()
        .gap(10.0)
        .child(card(
            PrinterModel::Pro,
            picked == Some(PrinterModel::Pro),
            format!("{key}-{}", PrinterModel::Pro.key()),
            pick,
        ))
        .child(card(
            PrinterModel::Original,
            picked == Some(PrinterModel::Original),
            format!("{key}-{}", PrinterModel::Original.key()),
            pick,
        ))
}

/// The help line under the cards.
pub fn help() -> El {
    text(HELP)
        .font(crate::view_kit::CAPTION)
        .color(muted())
        .w_full()
        .wrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cards_say_what_to_look_for() {
        assert_eq!(PRO_SIGNS[0], "An automatic film cutter at the exit");
        assert_eq!(PRO_SIGNS[1], "Came with Colorbox \"M1630 Pro\"");
        assert_eq!(PRO_SIGNS[2], "Holiday Mode and white ink circulation");
        assert_eq!(
            ORIGINAL_SIGNS[0],
            "No automatic cutter: you cut the film by hand"
        );
        assert_eq!(ORIGINAL_SIGNS[1], "Came with WellPrint");
        assert_eq!(ORIGINAL_SIGNS[2], "Nameplate model like DTJ2024-A050");
        assert!(HELP.starts_with("Not sure? Look for a cutter at the film exit"));
    }
}
