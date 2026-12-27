//! The carriage travel measurement dialog (`travel_ui.rs`).

use rune::tok::type_;
use rune::{El, col, el, row, text};
use rune_kit::{Button, ButtonVariant, Dialog, Kit, Progress, Switch};

use crate::State;
use crate::travel_ui::TravelUi;
use crate::view::{c, muted, txt};
use opendtf_usb::jog::COUNTS_PER_MM;

fn body(t: impl Into<String>) -> El {
    text(t.into())
        .font(type_::BODY)
        .color(txt())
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

fn kv(k: &str, v: String) -> El {
    row()
        .w_full()
        .child(
            text(k.to_string())
                .font(type_::LABEL)
                .color(muted())
                .grow(1.0),
        )
        .child(text(v).font(type_::LABEL).color(txt()))
}

fn mm(counts: i32) -> String {
    format!("{:.0} mm", counts as f64 / COUNTS_PER_MM)
}

pub fn dialog(s: &State, k: &Kit, layer: &mut Vec<El>) {
    let Some(ui) = &s.travel_ui else { return };
    let (title, content, actions): (&str, El, El) = match ui {
        TravelUi::Confirm { at_printer } => {
            let ok = *at_printer;
            let start = Button::new("Start").variant(ButtonVariant::Contrast);
            let start = if ok {
                start.on_press(|s: &mut State| s.travel_start())
            } else {
                start.disabled(true)
            };
            (
                "Measure the carriage travel?",
                col()
                    .w_full()
                    .gap(12.0)
                    .child(body(format!(
                        "OpenDTF moves the carriage slowly to {} from home, then out in {:.1} mm \
                         steps, and {:.0} mm steps past {}, checking it after each one. It stops \
                         at the first step the carriage doesn't reach or at the end sensor, \
                         brings it home and caps the head. About 2 minutes.",
                        mm(crate::print::TRAVEL_MEASURE_FROM),
                        crate::print::TRAVEL_MEASURE_STEP as f64 / COUNTS_PER_MM,
                        crate::print::TRAVEL_MEASURE_FINE as f64 / COUNTS_PER_MM,
                        mm(crate::print::TRAVEL_MEASURE_FINE_FROM)
                    )))
                    .child(note(
                        "• Nothing in the carriage's path.\n• Stay at the printer, with a hand \
                         near the power switch.\n• If the printer stops answering at the end, \
                         switch it off, slide the carriage back home by hand, then switch it \
                         on: some boards lock after the carriage meets the end.",
                    ))
                    .child(
                        row()
                            .gap(10.0)
                            .center_y()
                            .child(
                                Switch::new(ok)
                                    .label("I'm at the printer".to_string())
                                    .hide_label()
                                    .on_toggle(|s: &mut State| s.travel_toggle_at_printer())
                                    .build(k)
                                    .key("travel-at-printer"),
                            )
                            .child(text("I'm at the printer").font(type_::BODY).color(txt())),
                    ),
                row()
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .child(el().grow(1.0))
                    .child(
                        Button::new("Cancel")
                            .variant(ButtonVariant::Ghost)
                            .on_press(|s: &mut State| s.travel_close())
                            .build(k)
                            .key("travel-cancel"),
                    )
                    .child(start.build(k).key("travel-start")),
            )
        }
        TravelUi::Running { stopping } => {
            let last = match &s.print_flow {
                crate::PrintFlow::Manual { progress, .. } => progress.last.clone(),
                _ => String::new(),
            };
            // "clear at 12000 (400f=0x19)": the position reached so far.
            let at = last
                .strip_prefix("clear at ")
                .and_then(|r| r.split_whitespace().next())
                .and_then(|n| n.parse::<i32>().ok());
            let span = (opendtf_usb::travel::TRAVEL_TEST_MAX - crate::print::TRAVEL_MEASURE_FROM)
                .max(1) as f32;
            let frac = at.map(|a| {
                ((a - crate::print::TRAVEL_MEASURE_FROM).max(0) as f32 / span).clamp(0.0, 1.0)
            });
            let k_ = Kit::neutral(crate::theme::dark());
            let mut stop = Button::new(if *stopping { "Stopping…" } else { "Stop" })
                .variant(ButtonVariant::Outline);
            stop = if *stopping {
                stop.disabled(true)
            } else {
                stop.on_press(|s: &mut State| s.travel_stop())
            };
            (
                "Measuring carriage travel…",
                col()
                    .w_full()
                    .gap(12.0)
                    .child(Progress::new(frac).build(&k_).w_full())
                    .child(kv(
                        "Reached",
                        at.map_or("on its way".to_string(), |a| {
                            format!("{} counts · {}", crate::view_prefs::fmt_thousands(a), mm(a))
                        }),
                    ))
                    .child(note(if last.is_empty() {
                        "Starting…".to_string()
                    } else {
                        last
                    }))
                    .child(note(
                        "Stop finishes the step that's moving, brings the carriage home and \
                         caps the head; nothing is saved.",
                    )),
                row()
                    .w_full()
                    .child(el().grow(1.0))
                    .child(stop.build(k).key("travel-stop")),
            )
        }
        TravelUi::Done(out) => {
            let margin = s.print.margin_mm;
            let mut c_ = col().w_full().gap(10.0);
            match (out.last_clear, out.max_travel) {
                (Some(last), Some(m)) => {
                    c_ = c_
                        .child(body(match &out.stopped {
                            Some(_) => format!(
                                "The carriage cleared {} counts ({}), then couldn't go further.",
                                crate::view_prefs::fmt_thousands(last),
                                mm(last)
                            ),
                            None => format!(
                                "Reached OpenDTF's limit ({} counts, {}) without finding the end: \
                                 your printer goes at least this far.",
                                crate::view_prefs::fmt_thousands(last),
                                mm(last)
                            ),
                        }))
                        .child(kv(
                            "Travel to save",
                            format!(
                                "{} counts ({} back)",
                                crate::view_prefs::fmt_thousands(m),
                                last - m
                            ),
                        ))
                        .child(kv(
                            &format!("Printable width at {margin:.0} mm"),
                            s.fmt_len(crate::media::printable_width_mm(
                                margin,
                                m,
                                s.printer_model(),
                            )),
                        ));
                }
                _ => {
                    c_ = c_.child(body(
                        "The carriage didn't clear any step, so there's nothing to save.",
                    ));
                }
            }
            if let Some(why) = &out.stopped {
                c_ = c_.child(note(format!("Why it stopped: {why}")));
            }
            c_ = c_.child(match &out.returned {
                Ok(()) => note("The carriage is home and the head is capped."),
                Err(e) => text(format!(
                    "The carriage couldn't go home ({e}): the board locks after the carriage \
                     meets the end. Switch the printer off, slide the carriage back home by \
                     hand, then switch it on. The measurement is kept."
                ))
                .font(type_::LABEL)
                .color(c(0xf3d68a))
                .w_full()
                .wrap(),
            });
            // With a measurement already saved, keeping it is the default.
            let (current, _) = opendtf_protocol::profile::PrinterProfile::load();
            let measured = current.max_travel != opendtf_protocol::motion::DEFAULT_MAX_TRAVEL;
            let keep_first = measured && out.max_travel != Some(current.max_travel);
            let save = out.max_travel.map(|m| {
                Button::new(format!("Save {}", crate::view_prefs::fmt_thousands(m)))
                    .variant(if keep_first {
                        ButtonVariant::Outline
                    } else {
                        ButtonVariant::Contrast
                    })
                    .on_press(|s: &mut State| s.travel_save())
                    .build(k)
                    .key("travel-save")
            });
            let discard = if keep_first {
                Button::new(format!(
                    "Keep {}",
                    crate::view_prefs::fmt_thousands(current.max_travel)
                ))
                .variant(ButtonVariant::Contrast)
            } else {
                Button::new("Discard").variant(ButtonVariant::Ghost)
            };
            (
                "Carriage travel measured",
                c_,
                row()
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .child(el().grow(1.0))
                    .children(save)
                    .child(
                        discard
                            .on_press(|s: &mut State| s.travel_close())
                            .build(k)
                            .key("travel-discard"),
                    ),
            )
        }
        TravelUi::Failed(why) => (
            "Carriage travel not measured",
            col().w_full().gap(10.0).child(body(why.clone())),
            row().w_full().child(el().grow(1.0)).child(
                Button::new("OK")
                    .variant(ButtonVariant::Contrast)
                    .on_press(|s: &mut State| s.travel_close())
                    .build(k)
                    .key("travel-ok"),
            ),
        ),
    };
    let running = matches!(ui, TravelUi::Running { .. });
    Dialog::new("travel-measure", title)
        .width(520.0)
        .fit()
        .body_padded(true)
        .open(true)
        .on_close(move |s: &mut State| {
            if !running {
                s.travel_close()
            }
        })
        .child(content)
        .footer(actions)
        .build(k, layer);
}
