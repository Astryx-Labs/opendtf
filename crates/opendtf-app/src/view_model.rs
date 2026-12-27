//! "Which printer is this?" when a printer connects and no model is set.

use opendtf_protocol::model::PrinterModel;
use rune::tok::type_;
use rune::{Cursor, El, col, el, row, text};
use rune_kit::{Button, ButtonVariant, Dialog, Kit};

use crate::State;
use crate::printer_model::Pick;
use crate::view::{c, muted, txt};

fn choice(s: &State, p: Pick, name: &str, tag: &str, tag_color: u32, desc: &str) -> El {
    let on = s.model_pick == Some(p);
    let key = match p {
        Pick::Model(m) => format!("model-pick-{}", m.key()),
        Pick::NotListed => "model-pick-none".to_string(),
    };
    row()
        .key(key)
        .role("radio")
        .label(name.to_string())
        .focusable(true)
        .w_full()
        .padding(12.0)
        .gap(12.0)
        .radius(9.0)
        .border(1.5, c(if on { 0x4c8dff } else { 0x3a404c }))
        .fill(c(if on { 0x1a2234 } else { 0x1d2027 }))
        .hover(c(0x262b35))
        .cursor(Cursor::Pointer)
        .child(
            el().size(14.0, 14.0)
                .radius(7.0)
                .border(2.0, c(if on { 0x4c8dff } else { 0x6b7280 }))
                .fill(c(if on { 0x4c8dff } else { 0x1d2027 })),
        )
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(3.0)
                .child(
                    row()
                        .gap(8.0)
                        .center_y()
                        .child(text(name.to_string()).font(type_::LABEL).color(txt()))
                        .children((!tag.is_empty()).then(|| {
                            text(tag.to_string())
                                .font(crate::view_kit::CAPTION)
                                .color(c(tag_color))
                        })),
                )
                .child(
                    text(desc.to_string())
                        .font(crate::view_kit::CAPTION)
                        .color(muted())
                        .w_full()
                        .wrap(),
                ),
        )
        .on_press(move |s: &mut State| s.model_choose(p))
}

pub fn dialog(s: &State, k: &Kit, layer: &mut Vec<El>) {
    if !s.model_ask_open() {
        return;
    }
    let body = col()
        .w_full()
        .gap(10.0)
        .child(
            text(
                "A printer just connected over USB. Several printers use the same board, so \
                 OpenDTF can't tell which one it is. Pick yours so it moves, pumps and cuts the \
                 right way. Nothing moves until you choose.",
            )
            .font(type_::BODY)
            .color(txt())
            .w_full()
            .wrap(),
        )
        .child(choice(
            s,
            Pick::Model(PrinterModel::Pro),
            "M1630 Pro",
            "STABLE",
            0x5fd08a,
            "Lancelot M1630 Pro. Everything in OpenDTF is tested on it.",
        ))
        .child(choice(
            s,
            Pick::Model(PrinterModel::Original),
            "M1630",
            "ALPHA",
            0xe7b04b,
            "The original (non-Pro) M1630. It has printed on a real M1630, but print position, \
             Measure… and color still need work. Its cutter isn't driven.",
        ))
        .child(choice(
            s,
            Pick::NotListed,
            "My printer isn't listed",
            "",
            0,
            "OpenDTF won't move it. Help › Support bundle and the user guide explain what to \
             send so it can be added.",
        ))
        .child(
            text("You can change it any time in Settings › Printers › M1630.")
                .font(crate::view_kit::CAPTION)
                .color(muted()),
        );
    let label = match s.model_pick {
        Some(Pick::Model(m)) => format!("Use {}", m.label()),
        Some(Pick::NotListed) => "OK".to_string(),
        None => "Choose one".to_string(),
    };
    let mut go = Button::new(label).variant(ButtonVariant::Contrast);
    go = if s.model_pick.is_some() {
        go.on_press(|s: &mut State| s.model_confirm())
    } else {
        go.disabled(true)
    };
    let actions = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(el().grow(1.0))
        .child(
            Button::new("Not now")
                .variant(ButtonVariant::Ghost)
                .on_press(|s: &mut State| s.model_not_now())
                .build(k)
                .key("model-not-now"),
        )
        .child(go.build(k).key("model-use"));
    Dialog::new("model-ask", "Which printer is this?")
        .width(560.0)
        .fit()
        .body_padded(true)
        .open(true)
        .on_close(|s: &mut State| s.model_not_now())
        .child(body)
        .footer(actions)
        .build(k, layer);
}

/// "Try this profile on the printer?": a loaded (Alpha) profile's
/// first move waits for this.
pub fn confirm_dialog(s: &State, k: &Kit, layer: &mut Vec<El>) {
    if !s.profile_confirm_open {
        return;
    }
    let Some(m) = s.prefs.prefs.printer_model else {
        return;
    };
    let p = m.printer();
    let from = p.source.clone().unwrap_or_default();
    let body = col()
        .w_full()
        .gap(10.0)
        .child(
            text(format!(
                "{} is an Alpha printer profile, loaded from a file ({from}). Its values passed \
                 OpenDTF's safety check, but nobody has tried them on this printer yet.",
                p.name
            ))
            .font(type_::BODY)
            .color(txt())
            .w_full()
            .wrap(),
        )
        .child(
            text(
                "Stay at the printer with a hand near the power switch for the first moves, the \
                 first head clean (ink should reach the waste bottle) and the first print.",
            )
            .font(type_::BODY)
            .color(txt())
            .w_full()
            .wrap(),
        )
        .child(
            text("Asked once per profile. Settings › Printers › M1630 changes the profile.")
                .font(crate::view_kit::CAPTION)
                .color(muted()),
        );
    let actions = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(el().grow(1.0))
        .child(
            Button::new("Cancel")
                .variant(ButtonVariant::Ghost)
                .on_press(|s: &mut State| s.profile_confirm_cancel())
                .build(k)
                .key("profile-confirm-cancel"),
        )
        .child(
            Button::new("I'm at the printer: use it")
                .variant(ButtonVariant::Contrast)
                .on_press(|s: &mut State| s.confirm_profile())
                .build(k)
                .key("profile-confirm-ok"),
        );
    Dialog::new("profile-confirm", "Try this profile on the printer?")
        .width(520.0)
        .fit()
        .body_padded(true)
        .open(true)
        .click_outside(false)
        .on_close(|s: &mut State| s.profile_confirm_cancel())
        .child(body)
        .footer(actions)
        .build(k, layer);
}
