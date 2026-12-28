//! Settings › Maintenance › Waste ink bottle, and "How full was the
//! bottle?" (`waste.rs`).

use rune::tok::type_;
use rune::{Cursor, El, col, el, row, text};
use rune_kit::{
    Button, ButtonVariant, ControlSize, Dialog, Kit, Progress, SegmentedControl, Switch,
};

use crate::State;
use crate::view::{c, muted, txt};
use crate::view_prefs::{card, card_title, setting};
use crate::waste::ANSWERS;

pub fn card_el(s: &State, k: &Kit) -> El {
    let w = &s.prefs.prefs.waste;
    let learned = w.fraction().is_some();
    let status = if learned {
        format!(
            "Learned from {} {}",
            w.learned,
            if w.learned == 1 {
                "emptying"
            } else {
                "emptyings"
            }
        )
    } else {
        "Learning".to_string()
    };
    let title = row()
        .w_full()
        .center_y()
        .child(card_title("Waste ink bottle"))
        .child(text(status).font(type_::LABEL).color(muted()));
    let since = s.waste_since_line();
    let main = if let Some(f) = w.fraction() {
        let left = w.cleans_left().map_or(String::new(), |n| {
            format!(
                "≈ {n} {} until full",
                if n == 1 { "cleaning" } else { "cleanings" }
            )
        });
        let k_ = Kit::neutral(crate::theme::dark());
        row()
            .w_full()
            .px(18.0)
            .py(12.0)
            .gap(20.0)
            .center_y()
            .child(
                col()
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0)
                    .gap(7.0)
                    .child(
                        row()
                            .w_full()
                            .child(
                                text(format!("About {:.0} % full", f * 100.0))
                                    .font(type_::BODY)
                                    .color(if w.warn() { c(0xf3d68a) } else { txt() })
                                    .grow(1.0),
                            )
                            .child(text(left).font(type_::LABEL).color(muted())),
                    )
                    .child(Progress::new(Some(f as f32)).build(&k_).w_full())
                    .child(
                        text(since)
                            .font(type_::LABEL)
                            .color(muted())
                            .w_full()
                            .wrap(),
                    ),
            )
            .key("waste-estimate")
    } else {
        setting(
            &since,
            "Empty the bottle when it's getting full, then choose Printer › I emptied the waste \
             bottle…. OpenDTF learns how fast your printer fills it, then shows how full it is.",
            el(),
        )
        .key("waste-learning")
    };
    let pct = [70u8, 80, 90];
    let cur = pct.iter().position(|p| *p == w.warn_pct);
    let warn = setting(
        "Warn when it's about",
        "A status bar notice.",
        SegmentedControl::new(&["70 %", "80 %", "90 %"], cur)
            .on_pick(move |s: &mut State, i, _| s.set_prefs(|p| p.waste.warn_pct = pct[i]))
            .segment_size(52.0, 24.0)
            .fit()
            .build(k)
            .key("waste-warn"),
    );
    let mut rows = vec![main];
    if learned {
        rows.push(warn);
    }
    rows.push(pause_row(s, k, learned));
    rows.push(
        row().w_full().px(14.0).py(9.0).child(el().grow(1.0)).child(
            Button::new("I emptied the waste bottle…")
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut State| s.waste_ask())
                .build(k)
                .key("waste-emptied"),
        ),
    );
    card(Some(title), rows)
}

/// "Pause scheduled maintenance when the bottle is [− 90 % +] (on)":
/// disabled until the waste rate is learned.
fn pause_row(s: &State, k: &Kit, learned: bool) -> El {
    use crate::waste::{PAUSE_MAX, PAUSE_MIN, PAUSE_STEP};
    let w = &s.prefs.prefs.waste;
    let v = w.pause_pct;
    let live = learned && w.pause_on;
    let step = |title: &'static str, next: u8, key: &'static str| {
        let mut b = Button::new(title)
            .variant(ButtonVariant::Ghost)
            .control_size(ControlSize::Small);
        if !live || next == v {
            b = b.disabled(true);
        } else {
            b = b.on_press(move |s: &mut State| s.set_waste_pause_pct(next));
        }
        b.build(k).key(key)
    };
    let stepper = row()
        .gap(2.0)
        .center_y()
        .border(1.0, c(0x3a3f4a))
        .radius(8.0)
        .child(step(
            "−",
            v.saturating_sub(PAUSE_STEP).max(PAUSE_MIN),
            "waste-pause-minus",
        ))
        .child(
            row().w(44.0).center().child(
                text(format!("{v} %"))
                    .font(crate::view_kit::NUM)
                    .color(if live { txt() } else { muted() })
                    .key("waste-pause-value"),
            ),
        )
        .child(step(
            "+",
            (v + PAUSE_STEP).min(PAUSE_MAX),
            "waste-pause-plus",
        ));
    let mut toggle = Switch::new(w.pause_on)
        .label("Pause scheduled maintenance".to_string())
        .hide_label();
    toggle = if learned {
        toggle.on_toggle(|s: &mut State| s.set_prefs(|p| p.waste.pause_on = !p.waste.pause_on))
    } else {
        toggle.disabled(true)
    };
    setting(
        "Pause scheduled maintenance when the bottle is",
        if learned {
            "Scheduled runs that would fill it past this wait until you empty it. Printing and \
             the Printer menu still work."
        } else {
            "Available once OpenDTF has learned your printer's waste rate."
        },
        row()
            .gap(12.0)
            .center_y()
            .child(stepper)
            .child(toggle.build(k).key("waste-pause-on")),
    )
    .key("waste-pause")
}

/// "How full was the bottle?"
pub fn dialog(s: &State, k: &Kit, layer: &mut Vec<El>) {
    let Some(picked) = s.waste_answer else {
        return;
    };
    let counts = s.prefs.prefs.waste.counts();
    let mut answers = row().w_full().gap(8.0);
    for (i, (name, _)) in ANSWERS.iter().enumerate() {
        let on = picked == Some(i);
        answers = answers.child(
            row()
                .key(format!("waste-answer-{i}"))
                .role("radio")
                .label(format!("{name} full"))
                .focusable(true)
                .grow(1.0)
                .h(38.0)
                .radius(8.0)
                .center()
                .border(1.0, c(if on { 0x4c8dff } else { 0x3a404c }))
                .fill(c(if on { 0x1a2234 } else { 0x1d2027 }))
                .hover(c(0x262b35))
                .cursor(Cursor::Pointer)
                .child(text(name.to_string()).font(type_::BODY).color(txt()))
                .on_press(move |s: &mut State| s.waste_answer = Some(Some(i))),
        );
    }
    let body = col()
        .w_full()
        .gap(14.0)
        .child(
            text(format!(
                "Since you last emptied it: {counts}. Your answer teaches OpenDTF how fast your \
                 printer fills the bottle."
            ))
            .font(type_::BODY)
            .color(txt())
            .w_full()
            .wrap(),
        )
        .child(answers);
    let mut go = Button::new("Emptied").variant(ButtonVariant::Contrast);
    go = match picked {
        Some(i) => go.on_press(move |s: &mut State| s.waste_confirm(Some(ANSWERS[i].1))),
        None => go.disabled(true),
    };
    let actions = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(
            Button::new("Not sure, just reset")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut State| s.waste_confirm(None))
                .build(k)
                .key("waste-unsure"),
        )
        .child(el().grow(1.0))
        .child(
            Button::new("Cancel")
                .variant(ButtonVariant::Ghost)
                .on_press(|s: &mut State| s.waste_answer = None)
                .build(k)
                .key("waste-cancel"),
        )
        .child(go.build(k).key("waste-confirm"));
    Dialog::new("waste-emptied-dialog", "How full was the bottle?")
        .width(520.0)
        .fit()
        .body_padded(true)
        .open(true)
        .on_close(|s: &mut State| s.waste_answer = None)
        .child(body)
        .footer(actions)
        .build(k, layer);
}
