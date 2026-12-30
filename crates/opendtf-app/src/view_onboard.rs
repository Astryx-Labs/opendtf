//! The first-run onboarding sheet (board 44): a step bar, one step at a
//! time, and the footer (Skip setup · Back · the step's button); Done is a
//! three-point tour over the real window. See `onboard.rs`.

use rune::tok::type_;
use rune::{Cursor, El, Tx, col, el, row, text};
use rune_kit::{Button, ButtonVariant, Checkbox, Dialog, Kit, Select, SelectAppearance, TextInput};

use crate::State;
use crate::onboard::{Conn, RowKind, Step, search};
use crate::view::{c, muted, txt};
use crate::view_kit::{BODY, CAPTION};
use crate::view_prefs::{card, card_note, card_title, setting, switch};

const W: f32 = 640.0;

/// A select's choice handler.
type OnChoose = std::rc::Rc<dyn Fn(&mut State, &str)>;

fn accent() -> rune::Color {
    c(0x4c8dff)
}
fn amber() -> rune::Color {
    c(0xe5b94e)
}
fn green() -> rune::Color {
    c(0x4cc38a)
}

/// The step bar: done steps checked, the current one numbered in blue.
fn step_bar(s: &State, cur: Step) -> El {
    let steps = s.onboard_steps();
    let at = steps
        .iter()
        .position(|x| x.name() == cur.name())
        .unwrap_or(0);
    let mut r = row().key("onboard-steps").w_full().gap(6.0).center_y();
    for (i, st) in steps.iter().enumerate() {
        if i > 0 {
            r = r.child(el().h(1.0).w(14.0).fill(c(0x3a404c)));
        }
        let (mark, fg, bg) = if i < at {
            ("✓".to_string(), green(), c(0x1f3328))
        } else if i == at {
            ((i + 1).to_string(), c(0xffffff), accent())
        } else {
            ((i + 1).to_string(), muted(), c(0x262b35))
        };
        r = r.child(
            row()
                .key(format!("onboard-step-{i}"))
                .gap(5.0)
                .center_y()
                .child(
                    row()
                        .size(18.0, 18.0)
                        .radius(9.0)
                        .fill(bg)
                        .center()
                        .child(text(mark).font(CAPTION).color(fg)),
                )
                .child(
                    text(st.name())
                        .font(CAPTION)
                        .color(if i == at { txt() } else { muted() }),
                ),
        );
    }
    r
}

fn title(t: &str, sub: &str) -> El {
    col()
        .w_full()
        .gap(4.0)
        .child(text(t.to_string()).font(type_::TITLE).color(txt()))
        .children((!sub.is_empty()).then(|| {
            text(sub.to_string())
                .font(BODY)
                .color(muted())
                .w_full()
                .wrap()
        }))
}

fn numbered(n: usize, name: &str, line: &str) -> El {
    row()
        .w_full()
        .px(14.0)
        .py(9.0)
        .gap(12.0)
        .center_y()
        .child(
            row()
                .size(20.0, 20.0)
                .radius(10.0)
                .fill(accent())
                .center()
                .child(text(n.to_string()).font(CAPTION).color(c(0xffffff))),
        )
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(2.0)
                .child(text(name.to_string()).font(BODY).color(txt()))
                .child(text(line.to_string()).font(CAPTION).color(muted())),
        )
}

fn tag(t: &str) -> El {
    row()
        .px(5.0)
        .py(1.0)
        .radius(4.0)
        .border(1.0, amber())
        .child(text(t.to_string()).font(CAPTION).color(amber()))
}

fn link(k: &Kit, key: &'static str, t: &str, f: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    rune_kit::Link::new(t.to_string())
        .on_press(f)
        .build(k)
        .key(key)
}

/// Step 1.
fn welcome(s: &State, k: &Kit) -> El {
    let o = s.onboard.as_ref().expect("onboarding");
    col()
        .w_full()
        .gap(14.0)
        .child(title(
            "Welcome to OpenDTF",
            "Lay out DTF and paper sheets, edit artwork, and print on your printer. No other \
             software needed.",
        ))
        .child(card(
            None,
            vec![
                numbered(
                    1,
                    "Find your printers",
                    "On USB and your network. Nothing leaves this computer.",
                ),
                numbered(
                    2,
                    "Set media and ink",
                    "Filled in from each printer's profile.",
                ),
                numbered(
                    3,
                    "Print a check page",
                    "Optional. Nothing prints until you click.",
                ),
            ],
        ))
        .child(
            col()
                .w_full()
                .gap(3.0)
                .child(
                    Checkbox::new(o.updates)
                        .label("Keep OpenDTF up to date automatically".to_string())
                        .on_toggle(|s: &mut State| {
                            if let Some(o) = s.onboard.as_mut() {
                                o.updates = !o.updates;
                            }
                        })
                        .build(k)
                        .key("onboard-updates"),
                )
                .child(
                    text("Updates are signed and checked before they install.")
                        .font(CAPTION)
                        .color(muted())
                        .pl(28.0),
                ),
        )
        .child(
            text("About two minutes. Skip any step; everything here is also in Settings.")
                .font(CAPTION)
                .color(muted()),
        )
}

/// Step 2: what was found.
fn printers(s: &State, k: &Kit, pops: &mut Vec<El>) -> El {
    let o = s.onboard.as_ref().expect("onboarding");
    let rows = s.onboard_rows();
    let looking = s
        .escp
        .add
        .as_ref()
        .is_some_and(|a| a.found.is_none() || a.usb.is_none());
    let state_line = row()
        .gap(8.0)
        .center_y()
        .child(
            text(if looking {
                "Looking on USB and your network…"
            } else {
                "Looked on USB and your network."
            })
            .font(CAPTION)
            .color(muted()),
        )
        .child(link(k, "onboard-look", "Look again", |s: &mut State, _| {
            s.onboard_look()
        }));
    let mut list: Vec<El> = Vec::new();
    for (i, r) in rows.iter().enumerate() {
        let checked = s.onboard_checked(r);
        let key = r.key.clone();
        let check: El = if matches!(r.kind, RowKind::Unsupported) {
            el().size(18.0, 18.0)
        } else {
            Checkbox::new(checked)
                .label(r.title.clone())
                .hide_label()
                .on_toggle(move |s: &mut State| s.onboard_toggle(&key))
                .build(k)
                .key(format!("onboard-check-{i}"))
        };
        let right: Option<El> = match &r.kind {
            RowKind::M1630 => {
                let names = ["M1630 Pro", "M1630"];
                Some(
                    Select::new("onboard-m1630-model", &names)
                        .appearance(SelectAppearance::Field)
                        .width(150.0)
                        .current(Some(
                            if o.m1630_model == opendtf_protocol::model::PrinterModel::Original {
                                "M1630"
                            } else {
                                "M1630 Pro"
                            },
                        ))
                        .open(o.select == Some("onboard-m1630-model"))
                        .on_toggle(|s: &mut State| {
                            if let Some(o) = s.onboard.as_mut() {
                                o.select = if o.select.is_some() {
                                    None
                                } else {
                                    Some("onboard-m1630-model")
                                };
                            }
                        })
                        .on_close(|s: &mut State| {
                            if let Some(o) = s.onboard.as_mut() {
                                o.select = None;
                            }
                        })
                        .on_choose(|s: &mut State, v: &str, _| {
                            if let Some(o) = s.onboard.as_mut() {
                                o.m1630_model = if v == "M1630" {
                                    opendtf_protocol::model::PrinterModel::Original
                                } else {
                                    opendtf_protocol::model::PrinterModel::Pro
                                };
                            }
                        })
                        .build(k, pops),
                )
            }
            RowKind::Unsupported => Some(link(
                k,
                "onboard-add-os",
                "Add on this computer…",
                |s: &mut State, tx| s.open_os_printer_settings(tx),
            )),
            _ => None,
        };
        list.push(
            row()
                .key(format!("onboard-row-{i}"))
                .w_full()
                .px(14.0)
                .py(9.0)
                .gap(12.0)
                .center_y()
                .child(check)
                .child(
                    col()
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .gap(2.0)
                        .child(
                            row()
                                .gap(8.0)
                                .center_y()
                                .child(text(r.title.clone()).font(BODY).color(txt()))
                                .children(r.alpha.then(|| tag("ALPHA"))),
                        )
                        .child(
                            text(r.line.clone())
                                .font(CAPTION)
                                .color(muted())
                                .w_full()
                                .wrap(),
                        ),
                )
                .children(right),
        );
    }
    let found = if rows.is_empty() && !looking {
        col()
            .key("onboard-empty")
            .w_full()
            .padding(14.0)
            .gap(8.0)
            .radius(10.0)
            .fill(c(0x1d2027))
            .border(1.0, crate::view_kit::line())
            .child(text("No printers found yet").font(BODY).color(txt()))
            .child(card_note(
                "USB printer: plug in the cable and turn the printer on. On Windows, the M1630 \
                 may need its driver switched in the next step.",
            ))
            .child(card_note(
                "Wi-Fi printer: turn it on and join the same network as this computer.",
            ))
            .child(card_note(
                "Printer not here yet? Search for its model and add it now; OpenDTF finds it \
                 when you connect it.",
            ))
    } else {
        card(None, list).key("onboard-found")
    };
    col()
        .w_full()
        .gap(12.0)
        .child(title("Let's find your printers", ""))
        .child(state_line)
        .child(found)
        .child(card_title("Don't see yours?"))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .child(
                    Button::new("Search printer models…")
                        .variant(ButtonVariant::Neutral)
                        .on_press(|s: &mut State| s.set_onboard_step(Step::Search))
                        .build(k)
                        .key("onboard-search")
                        .grow(1.0),
                )
                .child(
                    Button::new("Add a printer on this computer…")
                        .variant(ButtonVariant::Neutral)
                        .on_press(|s: &mut State, tx: &mut Tx| s.open_os_printer_settings(tx))
                        .build(k)
                        .key("onboard-add-computer"),
                ),
        )
        .child(
            col()
                .w_full()
                .gap(3.0)
                .child(
                    Checkbox::new(o.design_only)
                        .label("I only design for now".to_string())
                        .on_toggle(|s: &mut State| {
                            if let Some(o) = s.onboard.as_mut() {
                                o.design_only = !o.design_only;
                            }
                        })
                        .build(k)
                        .key("onboard-design-only"),
                )
                .child(
                    text("No printer menus or driver. Turn them on anytime in Settings › General.")
                        .font(CAPTION)
                        .color(muted())
                        .pl(28.0),
                ),
        )
}

/// Printers › Search printer models….
fn search_page(s: &State, k: &Kit) -> El {
    let o = s.onboard.as_ref().expect("onboarding");
    let hits = search(&o.query.text);
    let total = crate::onboard::models().len();
    let input = TextInput::new(&o.query)
        .placeholder("Search printer models…")
        .label("Search printer models")
        .on_edit(|s: &mut State| &mut s.onboard.as_mut().expect("onboarding").query)
        .build(k)
        .key("onboard-query")
        .grow(1.0);
    let mut list: Vec<El> = Vec::new();
    let mut brand = "";
    for (b, id, name, line) in &hits {
        if *b != brand {
            brand = b;
            list.push(card_title(b).px(14.0).pt(8.0));
        }
        let on = o.pick.as_deref() == Some(id.as_str());
        let idc = id.clone();
        let alpha = !id.starts_with("m1630") || id == "m1630-original";
        list.push(
            row()
                .key(format!("onboard-model-{id}"))
                .role("button")
                .w_full()
                .px(14.0)
                .py(8.0)
                .gap(10.0)
                .center_y()
                .fill(if on { c(0x1f3350) } else { c(0x1d2027) })
                .cursor(Cursor::Pointer)
                .on_press(move |s: &mut State| s.onboard_pick(&idc))
                .child(
                    col()
                        .grow(1.0)
                        .gap(2.0)
                        .child(
                            row()
                                .gap(8.0)
                                .center_y()
                                .child(text(name.clone()).font(BODY).color(txt()))
                                .children(alpha.then(|| tag("ALPHA"))),
                        )
                        .child(text(line.clone()).font(CAPTION).color(muted())),
                )
                .children(on.then(|| text("✓").font(BODY).color(accent()))),
        );
    }
    let how = o
        .pick
        .as_deref()
        .filter(|p| !p.starts_with("m1630"))
        .map(|_| {
            let conn_btn = |t: &str, cn: Conn, key: &'static str| {
                Button::new(t.to_string())
                    .variant(if o.conn == cn {
                        ButtonVariant::Contrast
                    } else {
                        ButtonVariant::Neutral
                    })
                    .on_press(move |s: &mut State| {
                        if let Some(o) = s.onboard.as_mut() {
                            o.conn = cn;
                        }
                    })
                    .build(k)
                    .key(key)
            };
            let a = s.escp.add.as_ref();
            let check_line = match a.and_then(|a| a.check.clone()) {
                Some(Ok(m)) if s.escp_typed_ok() => format!("The printer says it's an {m}."),
                Some(Ok(m)) => format!("The printer says it's a {m}, not this model."),
                Some(Err(e)) => e,
                None => {
                    "Find the address on the printer's network settings page. OpenDTF asks the \
                     printer for its model before adding it."
                        .into()
                }
            };
            let mut c_ = col()
                .key("onboard-how")
                .w_full()
                .padding(12.0)
                .gap(8.0)
                .radius(10.0)
                .fill(c(0x1d2027))
                .border(1.0, crate::view_kit::line())
                .child(text("How is it connected?").font(BODY).color(txt()))
                .child(
                    row()
                        .gap(8.0)
                        .child(conn_btn("Wi-Fi", Conn::Wifi, "onboard-conn-wifi"))
                        .child(conn_btn("USB", Conn::Usb, "onboard-conn-usb"))
                        .child(conn_btn("Not yet", Conn::NotYet, "onboard-conn-later")),
                );
            if o.conn == Conn::Wifi
                && let Some(a) = a
            {
                c_ = c_
                    .child(
                        row()
                            .w_full()
                            .gap(8.0)
                            .child(
                                TextInput::new(&a.ip)
                                    .placeholder("192.168.1.")
                                    .label("IP address")
                                    .on_edit(|s: &mut State| {
                                        &mut s.escp.add.as_mut().expect("add").ip
                                    })
                                    .build(k)
                                    .key("onboard-ip")
                                    .grow(1.0),
                            )
                            .child(
                                Button::new("Check")
                                    .variant(ButtonVariant::Neutral)
                                    .disabled(a.checking)
                                    .on_press(|s: &mut State| s.escp_check_typed())
                                    .build(k)
                                    .key("onboard-check-ip"),
                            ),
                    )
                    .child(
                        text(check_line)
                            .font(CAPTION)
                            .color(muted())
                            .w_full()
                            .wrap(),
                    );
            }
            c_
        });
    col()
        .w_full()
        .gap(12.0)
        .child(title(
            "Find a printer model",
            "For a printer that isn't connected yet, or wasn't found.",
        ))
        .child(
            row().w_full().gap(10.0).center_y().child(input).child(
                text(format!("{} of {total} models", hits.len()))
                    .font(CAPTION)
                    .color(muted()),
            ),
        )
        .child(card(None, list).key("onboard-models"))
        .children(how)
        .child(
            row()
                .gap(4.0)
                .center_y()
                .child(
                    text("Empty search lists every model by brand.")
                        .font(CAPTION)
                        .color(muted()),
                )
                .child(link(
                    k,
                    "onboard-load-profile",
                    "Load a profile file…",
                    |s: &mut State, tx| s.choose_profile_file(tx),
                ))
                .child(text("for community profiles.").font(CAPTION).color(muted())),
        )
}

/// Step 3: only what needs doing (Windows' driver switch, Linux's rule),
/// then the other printers' states.
fn connect(s: &State, k: &Kit) -> El {
    let mut b = col()
        .w_full()
        .gap(12.0)
        .child(title("Connect your printers", ""));
    if s.printer_tools() && s.prefs.prefs.printer_model.is_some() {
        let needs: Vec<El> = crate::view_printer_tools::windows_driver_row(k)
            .into_iter()
            .chain(crate::view_printer_tools::linux_udev_row(k))
            .collect();
        let (dot, state) = crate::view::link_chip(s);
        let mut rows = vec![setting(
            &s.printer_name(),
            &state,
            el().size(8.0, 8.0).radius(4.0).fill(c(dot)),
        )];
        rows.extend(needs);
        b = b.child(card(None, rows).key("onboard-connect-m1630"));
    }
    let others: Vec<El> = s
        .printer_entries()
        .into_iter()
        .filter(|e| e.key.is_some())
        .map(|e| {
            setting(
                &e.name,
                &format!("{} · {}", e.state, e.line),
                el().size(8.0, 8.0).radius(4.0).fill(c(e.tone.rgb())),
            )
        })
        .collect();
    if !others.is_empty() {
        b = b
            .child(card_title("Your other printers"))
            .child(card(None, others));
    }
    b
}

/// Step 4: a group per added printer.
fn media(s: &State, k: &Kit, pops: &mut Vec<El>) -> El {
    let o = s.onboard.as_ref().expect("onboarding");
    let mut b = col().w_full().gap(10.0).child(title(
        "Media and ink",
        "Filled in from each printer's profile. Change anything later in Details….",
    ));
    let sel =
        |key: &'static str, names: Vec<String>, cur: String, pops: &mut Vec<El>, f: OnChoose| {
            Select::new(key, &names)
                .appearance(SelectAppearance::Field)
                .width(220.0)
                .placeholder("Choose…")
                .current((!cur.is_empty()).then_some(cur.as_str()))
                .open(o.select == Some(key))
                .on_toggle(move |s: &mut State| {
                    if let Some(o) = s.onboard.as_mut() {
                        o.select = if o.select == Some(key) {
                            None
                        } else {
                            Some(key)
                        };
                    }
                })
                .on_close(|s: &mut State| {
                    if let Some(o) = s.onboard.as_mut() {
                        o.select = None;
                    }
                })
                .on_choose(move |s: &mut State, v: &str, _| f(s, v))
                .build(k, pops)
                .key(key)
        };
    if s.printer_tools() && s.prefs.prefs.printer_model.is_some() {
        let names: Vec<String> = crate::media::ROLL_WIDTHS[..crate::media::CUSTOM_ROLL]
            .iter()
            .map(|r| r.0.to_string())
            .collect();
        let cur = crate::media::ROLL_WIDTHS[s
            .prefs
            .prefs
            .media
            .roll_preset
            .min(crate::media::CUSTOM_ROLL - 1)]
        .0
        .to_string();
        let roll = sel(
            "onboard-roll",
            names,
            cur,
            pops,
            std::rc::Rc::new(|s: &mut State, v: &str| {
                if let Some(i) = crate::media::ROLL_WIDTHS.iter().position(|r| r.0 == v) {
                    s.set_prefs(|p| p.media.roll_preset = i);
                    s.set_media(|m| m.roll_preset = i);
                }
            }),
        );
        let white = sel(
            "onboard-white",
            crate::WHITE_MODES.iter().map(|m| m.to_string()).collect(),
            crate::WHITE_MODES[s.print.white_mode.min(crate::WHITE_MODES.len() - 1)].to_string(),
            pops,
            std::rc::Rc::new(|s: &mut State, v: &str| {
                if let Some(i) = crate::WHITE_MODES.iter().position(|m| *m == v) {
                    s.set_print(|p| p.white_mode = i);
                }
            }),
        );
        b = b
            .child(card_title(&format!("{} · DTF film", s.printer_name())))
            .child(card(
                None,
                vec![
                    setting("Film roll", "", roll),
                    setting("White ink", "Where white prints under the colors.", white),
                ],
            ));
    }
    for p in s.escp_printers() {
        let id = p.id.clone();
        let papers: Vec<(String, String)> = p
            .profile()
            .map(|q| {
                q.papers()
                    .iter()
                    .map(|x| (x.id.clone(), x.name.clone()))
                    .collect()
            })
            .unwrap_or_default();
        let idp = id.clone();
        let pp = papers.clone();
        let paper = sel(
            "onboard-epson-paper",
            papers.iter().map(|x| x.1.clone()).collect(),
            p.paper_name(),
            pops,
            std::rc::Rc::new(move |s: &mut State, v: &str| {
                if let Some((pid, _)) = pp.iter().find(|x| x.1 == v) {
                    s.set_escp_paper(&idp, pid);
                }
            }),
        );
        let idi = id.clone();
        let ink = sel(
            "onboard-epson-ink",
            vec!["Sublimation ink".into(), "Epson ink".into()],
            match p.ink.as_str() {
                "epson" => "Epson ink",
                "sublimation" => "Sublimation ink",
                _ => "",
            }
            .into(),
            pops,
            std::rc::Rc::new(move |s: &mut State, v: &str| {
                s.onboard_set_ink(&idi, v == "Sublimation ink")
            }),
        );
        let idm = id.clone();
        let mirror = switch(
            k,
            "onboard-epson-mirror",
            "Mirror",
            p.mirror,
            move |s: &mut State| s.edit_escp_printer(&idm, |q| q.mirror = !q.mirror),
        );
        b = b
            .child(card_title(&format!("{} · Paper", p.name)))
            .child(card(
                None,
                vec![
                    setting("Paper", "", paper),
                    setting(
                        "Ink in the printer",
                        if p.ink == "epson" {
                            "OpenDTF's color for Epson ink comes later; prints use the sublimation set for now."
                        } else {
                            "Sets the built-in color and the Mirror default."
                        },
                        ink,
                    ),
                    setting("Mirror", "On for sublimation and transfer paper.", mirror),
                ],
            ));
    }
    for (i, p) in s.sys_printers().iter().enumerate() {
        let names: Vec<String> = opendtf_protocol::paper::Paper::PRESETS
            .iter()
            .map(|x| x.label())
            .collect();
        let paper = sel(
            "onboard-sys-paper",
            names,
            p.paper().label(),
            pops,
            std::rc::Rc::new(move |s: &mut State, v: &str| {
                if let Some(pp) = opendtf_protocol::paper::Paper::PRESETS
                    .iter()
                    .find(|x| x.label() == v)
                {
                    s.edit_sys_printer(i, |q| q.paper = pp.key());
                }
            }),
        );
        b = b
            .child(card_title(p.display_name()))
            .child(card(None, vec![setting("Paper", "", paper)]));
    }
    b
}

/// Step 5: one check per printer, each only on a click.
fn check(s: &State, k: &Kit) -> El {
    let mut rows: Vec<El> = Vec::new();
    if s.printer_tools() && s.prefs.prefs.printer_model.is_some() {
        rows.push(setting(
            &format!("{} · Nozzle check", s.printer_name()),
            "≈ 20 s. Shows every nozzle of every ink. Film loaded? The printer will move.",
            Button::new("Print nozzle check")
                .variant(ButtonVariant::Neutral)
                .on_press(|s: &mut State| s.request_nozzle_check())
                .build(k)
                .key("onboard-nozzle"),
        ));
    }
    for p in s.escp_printers() {
        let id = p.id.clone();
        rows.push(setting(
            &format!("{} · Test page", p.name),
            "Rulers, color patches and a gray ramp. Paper loaded?",
            Button::new("Print a test page")
                .variant(ButtonVariant::Neutral)
                .disabled(s.escp.sending)
                .on_press(move |s: &mut State| s.escp_test_page(&id))
                .build(k)
                .key("onboard-test-page"),
        ));
    }
    for (i, p) in s.sys_printers().iter().enumerate() {
        rows.push(setting(
            &format!("{} · Size test", p.display_name()),
            "A 100 mm square to measure.",
            Button::new("Print a size test")
                .variant(ButtonVariant::Neutral)
                .disabled(s.sys.sending)
                .on_press(move |s: &mut State| s.sys_size_test(i))
                .build(k)
                .key("onboard-size-test"),
        ));
    }
    col()
        .w_full()
        .gap(12.0)
        .child(title(
            "Print a check page",
            "Optional. One page per printer to make sure ink and placement are right.",
        ))
        .child(card(None, rows).key("onboard-checks"))
        .children(s.message.clone().map(|m| {
            row()
                .key("onboard-check-note")
                .w_full()
                .padding(10.0)
                .gap(10.0)
                .center_y()
                .radius(8.0)
                .fill(c(0x1d2027))
                .child(el().size(8.0, 8.0).radius(4.0).fill(green()))
                .child(text(m).font(CAPTION).color(txt()).w_full().wrap())
        }))
        .child(
            text(
                "Gaps in the nozzle check? Run Printer › Head cleaning, then check again. \
                 Placement off on the test page? Settings › Calibration.",
            )
            .font(CAPTION)
            .color(muted())
            .w_full()
            .wrap(),
        )
}

/// Step 6: the three-point tour over the real window.
fn tour(k: &Kit, layer: &mut Vec<El>, win: (f32, f32)) {
    let (w, h) = (win.0.max(800.0), win.1.max(600.0));
    let callout = |key: &'static str, n: usize, name: &str, body: &str, x: f32, y: f32| {
        col()
            .key(key)
            .absolute(x, y)
            .w(260.0)
            .padding(12.0)
            .gap(4.0)
            .radius(10.0)
            .fill(c(0x1d2027))
            .border(1.5, accent())
            .child(
                row()
                    .gap(8.0)
                    .center_y()
                    .child(
                        row()
                            .size(20.0, 20.0)
                            .radius(10.0)
                            .fill(accent())
                            .center()
                            .child(text(n.to_string()).font(CAPTION).color(c(0xffffff))),
                    )
                    .child(text(name.to_string()).font(BODY).color(txt())),
            )
            .child(
                text(body.to_string())
                    .font(CAPTION)
                    .color(txt())
                    .w_full()
                    .wrap(),
            )
    };
    let done = row()
        .key("onboard-done")
        .absolute(24.0, h - 140.0)
        .w(440.0)
        .padding(14.0)
        .gap(12.0)
        .center_y()
        .radius(10.0)
        .fill(c(0x1d2027))
        .border(1.0, crate::view_kit::line())
        .child(
            col()
                .grow(1.0)
                .gap(3.0)
                .child(text("You're all set").font(BODY).color(txt()))
                .child(
                    text("Help › Getting started has more.")
                        .font(CAPTION)
                        .color(muted()),
                ),
        )
        .child(
            Button::new("Start designing")
                .variant(ButtonVariant::Contrast)
                .on_press(|s: &mut State| s.close_onboarding(false))
                .build(k)
                .key("onboard-start"),
        );
    layer.push(
        el().key("onboard-tour")
            .absolute(0.0, 0.0)
            .size(w, h)
            .fill(c(0x050608).alpha(0.55))
            .on_press(|_: &mut State| {})
            .on_key(|s: &mut State, ev: &rune::KeyEvent, _: &mut Tx| {
                if ev.key == rune::Key::Escape {
                    s.close_onboarding(false);
                    true
                } else {
                    false
                }
            })
            .child(callout(
                "onboard-tour-1",
                1,
                "Add artwork",
                "Drop images on the sheet, or click Add artwork. OpenDTF places them; Auto-nest \
                 packs them onto the least film.",
                (w / 2.0 - 130.0).max(260.0),
                h / 2.0 + 60.0,
            ))
            .child(callout(
                "onboard-tour-2",
                2,
                "Your printer",
                "Shows the chosen printer and its state. Click to pick another, or to add one.",
                w - 720.0,
                96.0,
            ))
            .child(callout(
                "onboard-tour-3",
                3,
                "Print sheet",
                "✓ checks the sheet first. Print sheet shows the plan and asks before anything \
                 moves.",
                w - 290.0,
                96.0,
            ))
            .child(done),
    );
}

/// The onboarding sheet (or its tour).
pub fn sheet(s: &State, k: &Kit, layer: &mut Vec<El>, win: (f32, f32)) {
    let Some(o) = &s.onboard else {
        return;
    };
    if o.step == Step::Done {
        tour(k, layer, win);
        return;
    }
    let mut pops = Vec::new();
    let body = match o.step {
        Step::Welcome => welcome(s, k),
        Step::Printers => printers(s, k, &mut pops),
        Step::Search => search_page(s, k),
        Step::Connect => connect(s, k),
        Step::Media => media(s, k, &mut pops),
        Step::Check => check(s, k),
        Step::Done => el(),
    };
    let next = match o.step {
        Step::Welcome => "Get started".to_string(),
        Step::Printers => match s.onboard_count() {
            0 => "Continue".into(),
            1 => "Add 1 printer".into(),
            n => format!("Add {n} printers"),
        },
        Step::Search => "Add printer".into(),
        _ => "Continue".into(),
    };
    let skip = match o.step {
        Step::Check => "Skip for now",
        Step::Search => "",
        _ => "Skip setup",
    };
    let footer = row()
        .w_full()
        .px(16.0)
        .py(12.0)
        .gap(8.0)
        .center_y()
        .children((!skip.is_empty()).then(|| {
            Button::new(skip.to_string())
                .variant(ButtonVariant::Ghost)
                .on_press(move |s: &mut State| {
                    if skip == "Skip for now" {
                        s.onboard_next();
                    } else {
                        s.close_onboarding(true);
                    }
                })
                .build(k)
                .key("onboard-skip")
        }))
        .child(el().grow(1.0))
        .children((o.step != Step::Welcome).then(|| {
            Button::new("Back")
                .variant(ButtonVariant::Ghost)
                .on_press(|s: &mut State| s.onboard_back())
                .build(k)
                .key("onboard-back")
        }))
        .child(
            Button::new(next)
                .variant(ButtonVariant::Contrast)
                .disabled(o.step == Step::Search && o.pick.is_none())
                .on_press(|s: &mut State| s.onboard_next())
                .build(k)
                .key("onboard-next"),
        );
    Dialog::new("onboard", "Set up OpenDTF")
        .header(false)
        .width(W)
        .fit()
        .body_padded(true)
        .open(true)
        .click_outside(false)
        .on_close(|s: &mut State| s.close_onboarding(true))
        .child(
            col().w_full().gap(16.0).child(step_bar(s, o.step)).child(
                col()
                    .w_full()
                    .max_h(560.0)
                    .scroll(rune::ScrollSpec {
                        stick_bottom: false,
                    })
                    .child(body),
            ),
        )
        .footer(footer)
        .build(k, layer);
    layer.extend(pops);
}
