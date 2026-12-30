//! The views of printers on OpenDTF's own driver (`escp_ui.rs`): their
//! group in Settings › Printers, Add a printer…, Details… and the Print
//! dialog (board 41).

use rune::tok::type_;
use rune::{El, SurfaceFit, Tx, col, el, row, text};
use rune_kit::{
    Button, ButtonVariant, Dialog, Kit, Progress, RadioItem, Select, SelectAppearance, Switch,
    TextInput,
};

use crate::State;
use crate::escp_ui::{EscpState, Ink, Pick, profile_for_model, profiles};
use crate::view::{c, muted, txt};
use crate::view_kit::{BODY, CAPTION};
use crate::view_prefs::{card, card_note, card_title, setting};

fn green() -> rune::Color {
    c(0x4cc38a)
}
fn accent() -> rune::Color {
    c(0x4c8dff)
}
fn amber() -> rune::Color {
    c(0xe7b04b)
}

/// A state's color.
fn state_color(st: &EscpState) -> rune::Color {
    match st {
        EscpState::Online | EscpState::Ready | EscpState::Connected => green(),
        EscpState::Printing => accent(),
        EscpState::InkLow | EscpState::Offline | EscpState::NotFound => amber(),
        EscpState::InkEmpty
        | EscpState::OutOfPaper
        | EscpState::Jammed
        | EscpState::CoverOpen
        | EscpState::Stopped => c(0xf06b6b),
        EscpState::Unknown => muted(),
    }
}

/// A small outlined tag: ALPHA, LATER, NEW.
fn tag(t: &str, fg: rune::Color) -> El {
    row()
        .px(5.0)
        .py(1.0)
        .radius(4.0)
        .border(1.0, fg)
        .child(text(t.to_string()).font(CAPTION).color(fg))
}

fn alpha() -> El {
    tag("ALPHA", amber())
}

fn later() -> El {
    tag("LATER", muted())
}

/// A name with a tag after it.
fn name_with(name: &str, t: El) -> El {
    row()
        .gap(8.0)
        .center_y()
        .child(text(name.to_string()).font(BODY).color(txt()))
        .child(t)
}

/// A group title with a line after it.
fn group_title(t: &str, line: &str) -> El {
    row()
        .gap(10.0)
        .center_y()
        .child(card_title(t).grow(0.0))
        .child(text(line.to_string()).font(CAPTION).color(muted()))
}

/// An ink's bar color.
fn ink_color(ch: char) -> rune::Color {
    c(match ch {
        'C' => 0x3fb8e8,
        'M' => 0xe0479e,
        'Y' => 0xe8d23f,
        _ => 0xcfd3da,
    })
}

/// Ink bars, C M Y K (as reported).
fn ink_bars(inks: &[Ink], tall: f32) -> El {
    let w = if tall > 20.0 { 8.0 } else { 5.0 };
    row()
        .gap(3.0)
        .role("img")
        .label(
            inks.iter()
                .map(|i| format!("{} {}%", i.color, i.pct))
                .collect::<Vec<_>>()
                .join(", "),
        )
        .children(inks.iter().map(|i| {
            let h = tall * (i.pct as f32 / 100.0).clamp(0.0, 1.0);
            col()
                .size(w, tall)
                .radius(1.0)
                .fill(c(0x2a2e37))
                .justify_end()
                .child(el().w(w).h(h).fill(ink_color(i.color)))
        }))
}

/// Settings › Printers: the OpenDTF driver group (one row per printer).
pub fn printers_group(s: &State, k: &Kit) -> Option<El> {
    if s.escp_printers().is_empty() {
        return None;
    }
    let rows = s
        .escp_printers()
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let st = s.escp_status(&p.id);
            let col_ = state_color(&st.state);
            let id = p.id.clone();
            row()
                .key(format!("prefs-escp-row-{i}"))
                .w_full()
                .px(14.0)
                .py(10.0)
                .gap(12.0)
                .center_y()
                .child(el().size(10.0, 10.0).radius(5.0).fill(col_))
                .child(
                    col()
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .gap(3.0)
                        .child(name_with(&p.name, alpha()))
                        .child(text(p.summary()).font(CAPTION).color(muted())),
                )
                .children((!st.inks.is_empty()).then(|| ink_bars(&st.inks, 18.0)))
                .child(text(st.state.label()).font(CAPTION).color(col_))
                .child(
                    Button::new("Details…")
                        .variant(ButtonVariant::Neutral)
                        .on_press(move |s: &mut State| s.open_escp_details(&id))
                        .build(k)
                        .key(format!("prefs-escp-details-{i}")),
                )
        })
        .collect();
    Some(
        card(
            Some(group_title(
                "OpenDTF driver",
                "Printed by OpenDTF directly. No other software needed.",
            )),
            rows,
        )
        .key("prefs-escp-card"),
    )
}

/// A radio row in the Add sheet.
fn pick_row(k: &Kit, key: String, on: bool, enabled: bool, name: &str, line: El, p: Pick) -> El {
    let content = col()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .gap(3.0)
        .child(
            text(name.to_string())
                .font(BODY)
                .color(if enabled { txt() } else { muted() }),
        )
        .child(line);
    let radio = RadioItem::new(name.to_string(), on)
        .content(content)
        .disabled(!enabled)
        .on_select(move |s: &mut State| s.escp_pick(p))
        .build(k)
        .key(key);
    row()
        .w_full()
        .px(14.0)
        .py(9.0)
        .fill(if on { c(0x1b2433) } else { c(0x17191e) })
        .child(radio)
}

/// Add a printer…: found on the network, connected by USB, a typed IP
/// address, and the computer's printers.
pub fn add_sheet(s: &State, k: &Kit, layer: &mut Vec<El>) {
    let Some(a) = &s.escp.add else {
        return;
    };
    let mut pops = Vec::new();
    let added_model = |id: &str| s.escp_printers().iter().any(|p| p.profile == id);
    // Found on your network.
    let mut net = Vec::new();
    match &a.found {
        None => net.push(card_note("Looking on your network…")),
        Some(Err(e)) => net.push(card_note(format!("Couldn't look on the network: {e}"))),
        Some(Ok(v)) if v.is_empty() => net.push(card_note(
            "No printers found on your network. Check the printer is on the same Wi-Fi, or enter \
             its IP address below.",
        )),
        Some(Ok(v)) => {
            for (i, f) in v.iter().enumerate() {
                let on = a.pick == Some(Pick::Found(i));
                let line = match profile_for_model(&f.model) {
                    Some(_) => row()
                        .gap(6.0)
                        .center_y()
                        .child(text(format!("{} ·", f.addr)).font(CAPTION).color(muted()))
                        .child(text("Supported by OpenDTF").font(CAPTION).color(green()))
                        .child(alpha()),
                    None => row().child(
                        text(format!(
                            "{} · Not supported yet. Use it as a printer on this computer.",
                            f.addr
                        ))
                        .font(CAPTION)
                        .color(muted()),
                    ),
                };
                net.push(pick_row(
                    k,
                    format!("escp-add-found-{i}"),
                    on,
                    true,
                    &f.model,
                    line,
                    Pick::Found(i),
                ));
            }
        }
    }
    // Connected by USB.
    let mut usb = Vec::new();
    if s.printer_tools() {
        usb.push(pick_row(
            k,
            "escp-add-usb-m1630".into(),
            false,
            false,
            &s.printer_name(),
            text("Already added").font(CAPTION).color(muted()),
            Pick::Typed,
        ));
    }
    match &a.usb {
        None => usb.push(card_note("Looking for USB printers…")),
        Some(ids) => {
            for (i, id) in ids.iter().enumerate() {
                let Some(p) = crate::escp_ui::profile(id) else {
                    continue;
                };
                let on = a.pick == Some(Pick::Usb(i));
                let already = s.escp_printers().iter().any(|q| q.profile == *id && q.usb);
                usb.push(pick_row(
                    k,
                    format!("escp-add-usb-{i}"),
                    on,
                    !already,
                    &p.name,
                    if already {
                        text("Already added").font(CAPTION).color(muted())
                    } else {
                        row()
                            .gap(6.0)
                            .child(text("Supported by OpenDTF").font(CAPTION).color(green()))
                            .child(alpha())
                    },
                    Pick::Usb(i),
                ));
            }
            if ids.is_empty() {
                usb.push(card_note(
                    "Nothing else found. Connect the printer, turn it on, and it shows here.",
                ));
            }
        }
    }
    // Enter an IP address.
    let models: Vec<String> = profiles().iter().map(|p| p.name.clone()).collect();
    let cur_model = a
        .model
        .as_deref()
        .and_then(crate::escp_ui::profile)
        .map(|p| p.name);
    let model_sel = Select::new("escp-add-model", &models)
        .label("Model")
        .placeholder("Choose the model")
        .appearance(SelectAppearance::Field)
        .width(200.0)
        .current(cur_model.as_deref())
        .open(s.escp.select == Some("escp-add-model"))
        .on_toggle(|s: &mut State| {
            s.escp.select = if s.escp.select == Some("escp-add-model") {
                None
            } else {
                Some("escp-add-model")
            }
        })
        .on_close(|s: &mut State| s.escp.select = None)
        .on_choose(|s: &mut State, v: &str, _| {
            if let Some(p) = profiles().into_iter().find(|p| p.name == v) {
                s.escp_typed_model(&p.id);
            }
        })
        .build(k, &mut pops);
    let ip = TextInput::new(&a.ip)
        .placeholder("192.168.1.")
        .label("IP address")
        .on_edit(|s: &mut State| &mut s.escp.add.as_mut().expect("the Add sheet").ip)
        .on_change(|s: &mut State, _: &mut Tx| {
            if let Some(a) = s.escp.add.as_mut() {
                a.check = None;
                a.pick = Some(Pick::Typed);
            }
        })
        .build(k)
        .key("escp-add-ip")
        .grow(1.0);
    let check_line = match (&a.check, a.checking) {
        (_, true) => text("Asking the printer for its model…").font(CAPTION).color(muted()),
        (Some(Ok(m)), _) if s.escp_typed_ok() => {
            text(format!("The printer says it's an {m}.")).font(CAPTION).color(green())
        }
        (Some(Ok(m)), _) => text(format!(
            "The printer says it's a {m}, not the model you picked. It can't be added as that model."
        ))
        .font(CAPTION)
        .color(c(0xf06b6b)),
        (Some(Err(e)), _) => text(e.clone()).font(CAPTION).color(c(0xf06b6b)),
        (None, _) => text(
            "For a printer that isn't found above. Find its address on the printer's network \
             settings page.",
        )
        .font(CAPTION)
        .color(muted()),
    };
    let typed = col()
        .w_full()
        .px(14.0)
        .py(9.0)
        .gap(6.0)
        .child(
            row()
                .w_full()
                .gap(12.0)
                .center_y()
                .child(ip)
                .child(model_sel)
                .child(
                    Button::new("Check")
                        .variant(ButtonVariant::Neutral)
                        .disabled(a.model.is_none() || a.checking)
                        .on_press(|s: &mut State| s.escp_check_typed())
                        .build(k)
                        .key("escp-add-check"),
                ),
        )
        .child(check_line.w_full().wrap());
    // Printers on this computer (through their own driver).
    let mut comp = Vec::new();
    match s.sys_listed() {
        None => comp.push(card_note("Looking for this computer's printers…")),
        Some(Err(e)) => comp.push(card_note(format!("Couldn't list the printers: {e}"))),
        Some(Ok(list)) => {
            if list.is_empty() {
                comp.push(card_note("This computer has no printers set up yet."));
            }
            for p in list {
                let added = s.sys_printers().iter().any(|a| a.name == p.name);
                let ours = profile_for_model(&p.description).is_some();
                let name = p.name.clone();
                let line = if added {
                    "Already added".to_string()
                } else if ours {
                    "OpenDTF's driver can print to this one too: pick it above.".into()
                } else {
                    p.state.label().to_string()
                };
                comp.push(setting(
                    &p.description,
                    &line,
                    if added {
                        el()
                    } else {
                        Button::new("Add")
                            .variant(ButtonVariant::Neutral)
                            .on_press(move |s: &mut State| {
                                s.add_sys_printer(&name);
                                s.close_add_printer();
                            })
                            .build(k)
                    },
                ));
            }
        }
    }
    // What the picked one is.
    let picked = s.escp_pick_target().map(|(p, wifi, _)| {
        let via = if wifi.is_some() { "Wi-Fi" } else { "USB" };
        col()
            .key("escp-add-picked")
            .w_full()
            .padding(12.0)
            .radius(8.0)
            .fill(c(0x1d2a3a))
            .border(1.0, c(0x2e4a7a))
            .child(
                text(format!(
                    "{} on {via}. OpenDTF prints to it directly with its own driver: its own \
                     color, ink dots and passes. No Epson software needed. Printer profile: {} \
                     (Alpha). Check your first prints with Print a test page.",
                    p.name, p.name
                ))
                .font(CAPTION)
                .color(txt())
                .w_full()
                .wrap(),
            )
    });
    let unsupported = s.escp_pick_unsupported();
    let can_add = s.escp_pick_target().is_some()
        && (s.escp_printers().len() < crate::escp_ui::MAX_ESCP
            || s.escp_pick_target()
                .is_some_and(|(p, _, _)| added_model(&p.id)));
    let add = if unsupported {
        Button::new("Add on this computer…")
            .variant(ButtonVariant::Contrast)
            .on_press(|s: &mut State, tx: &mut Tx| s.open_os_printer_settings(tx))
            .build(k)
            .key("escp-add-go")
    } else {
        Button::new("Add printer")
            .variant(ButtonVariant::Contrast)
            .disabled(!can_add)
            .on_press(|s: &mut State| s.add_escp_printer())
            .build(k)
            .key("escp-add-go")
    };
    let footer = row()
        .w_full()
        .px(16.0)
        .py(12.0)
        .gap(8.0)
        .center_y()
        .child(
            Button::new("Look again")
                .variant(ButtonVariant::Ghost)
                .on_press(|s: &mut State| s.escp_look())
                .build(k)
                .key("escp-add-look"),
        )
        .child(el().grow(1.0))
        .child(
            Button::new("Cancel")
                .variant(ButtonVariant::Ghost)
                .on_press(|s: &mut State| s.close_add_printer())
                .build(k)
                .key("escp-add-cancel"),
        )
        .child(add);
    let body = col()
        .w_full()
        .gap(12.0)
        .child(card(Some(card_title("Found on your network")), net).key("escp-add-net"))
        .child(card(Some(card_title("Connected by USB")), usb).key("escp-add-usbs"))
        .child(card(Some(card_title("Enter an IP address")), vec![typed]).key("escp-add-typed"))
        .child(
            card(
                Some(group_title(
                    "Printers on this computer",
                    "Through the printer's own driver",
                )),
                comp,
            )
            .key("escp-add-computer"),
        )
        .children(picked);
    Dialog::new("escp-add", "Add a printer")
        .width(660.0)
        .fit()
        .body_padded(true)
        .open(true)
        .on_close(|s: &mut State| s.close_add_printer())
        .child(body)
        .footer(footer)
        .build(k, layer);
    layer.extend(pops);
}

/// Details… for a printer on OpenDTF's driver.
pub fn details(s: &State, k: &Kit, layer: &mut Vec<El>) {
    use crate::view_details::{Head, Kind, head_line, muted_line, sheet};
    let Some(id) = s.escp.details.clone() else {
        return;
    };
    let Some(p) = s.escp_printer(&id).cloned() else {
        return;
    };
    let mut pops = Vec::new();
    let st = s.escp_status(&p.id);
    let usb = p.via_usb();
    let prof = p.profile();
    // ── General: connection and the printer profile.
    let mut conns = Vec::new();
    if let Some(w) = &p.wifi {
        conns.push(format!("Wi-Fi · {}", w.ip));
    }
    if p.usb {
        conns.push("USB".into());
    }
    let cur = p.connection_label();
    let idc = id.clone();
    let conn = if conns.len() < 2 {
        text(cur.clone()).font(CAPTION).color(txt())
    } else {
        Select::new("escp-conn", &conns)
            .label("Connection")
            .appearance(SelectAppearance::Field)
            .width(216.0)
            .current(Some(cur.as_str()))
            .open(s.escp.select == Some("escp-conn"))
            .on_toggle(|s: &mut State| {
                s.escp.select = if s.escp.select == Some("escp-conn") {
                    None
                } else {
                    Some("escp-conn")
                }
            })
            .on_close(|s: &mut State| s.escp.select = None)
            .on_choose(move |s: &mut State, v: &str, _| {
                let usb = v == "USB";
                s.edit_escp_printer(&idc, |q| q.use_usb = usb);
            })
            .build(k, &mut pops)
    };
    let conn_help = match &p.wifi {
        Some(w) if !usb && !w.found_as.is_empty() => {
            format!("Found on your network as {}.", w.found_as)
        }
        Some(w) if !usb && w.typed => {
            "Typed by hand; its model is checked before every print.".into()
        }
        _ if usb && cfg!(target_os = "linux") => {
            "Linux: allow USB access once with the udev rule in the guide (like the M1630's)."
                .into()
        }
        _ => String::new(),
    };
    let mut general = vec![setting("Connection", &conn_help, conn)];
    if usb && crate::windows() {
        general.push(setting_tagged(
            "USB driver",
            later(),
            "While OpenDTF's driver is on, Epson's own printing doesn't work on this USB port. \
             Switch back any time.",
            Button::new("Switch…")
                .variant(ButtonVariant::Neutral)
                .disabled(true)
                .build(k)
                .key("escp-usb-switch"),
        ));
    }
    let version = prof
        .as_ref()
        .map(|q| q.file.printer.version.clone())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "0.1".into());
    let open = s.escp.profile_details;
    general.push(setting(
        "Printer profile",
        &format!("Version {version} · built in"),
        Button::new(if open { "Hide details" } else { "Details…" })
            .variant(ButtonVariant::Neutral)
            .on_press(|s: &mut State| s.escp.profile_details = !s.escp.profile_details)
            .build(k)
            .key("escp-profile-details"),
    ));
    if open && let Some(q) = &prof {
        general.push(card_note(format!(
            "{} ({}) · version {version} · built into OpenDTF · USB {:04x}:{:04x} · {}",
            q.name,
            q.id,
            q.usb.0,
            q.usb.1,
            crate::escp_ui::color_name(&p)
        )));
    }
    // ── Page & color.
    let papers: Vec<(String, String)> = prof
        .as_ref()
        .map(|q| {
            q.papers()
                .iter()
                .map(|x| (x.id.clone(), x.name.clone()))
                .collect()
        })
        .unwrap_or_default();
    let names: Vec<String> = papers.iter().map(|x| x.1.clone()).collect();
    let cur_paper = p.paper_name();
    let idp = id.clone();
    let paper_sel = Select::new("escp-paper", &names)
        .label("Paper")
        .appearance(SelectAppearance::Field)
        .width(216.0)
        .current(Some(cur_paper.as_str()))
        .open(s.escp.select == Some("escp-paper"))
        .on_toggle(|s: &mut State| {
            s.escp.select = if s.escp.select == Some("escp-paper") {
                None
            } else {
                Some("escp-paper")
            }
        })
        .on_close(|s: &mut State| s.escp.select = None)
        .on_choose(move |s: &mut State, v: &str, _| {
            if let Some((pid, _)) = papers.iter().find(|x| x.1 == v) {
                s.set_escp_paper(&idp, pid);
            }
        })
        .build(k, &mut pops)
        .key("escp-paper");
    let margins = prof
        .as_ref()
        .map(opendtf_rip::escp::margins_in)
        .unwrap_or([0.18; 4]);
    let mut paper_line = if margins.iter().all(|m| (m - margins[0]).abs() < 0.001) {
        format!(
            "Margins {:.2} in ({:.1} mm) on every side, set by the printer.",
            margins[0],
            margins[0] * 25.4
        )
    } else {
        format!(
            "Margins {} mm (left, top, right, bottom), set by the printer.",
            margins
                .iter()
                .map(|m| format!("{:.1}", m * 25.4))
                .collect::<Vec<_>>()
                .join(" / ")
        )
    };
    if p.paper_short() == "A4" {
        paper_line += " A4 isn't checked on this printer yet: print a test page on it first.";
    }
    let idm = id.clone();
    let mirror = Switch::new(p.mirror)
        .label("Mirror".to_string())
        .hide_label()
        .on_toggle(move |s: &mut State| s.edit_escp_printer(&idm, |q| q.mirror = !q.mirror))
        .build(k)
        .key("escp-mirror");
    let page = vec![
        setting("Paper", &paper_line, paper_sel),
        setting("Mirror", "On for sublimation and transfer paper.", mirror),
        setting(
            "Color",
            "Built in for this printer and its ink.",
            text(crate::escp_ui::color_name(&p))
                .font(CAPTION)
                .color(txt()),
        ),
    ];
    // ── Maintenance.
    let idt = id.clone();
    let test = Button::new("Print a test page")
        .variant(ButtonVariant::Neutral)
        .disabled(s.escp.sending)
        .on_press(move |s: &mut State| s.escp_test_page(&idt))
        .build(k)
        .key("escp-test-page");
    const TABS: [&str; 3] = ["General", "Page & color", "Maintenance"];
    let tab = s.details_tab(Kind::Epson, TABS.len());
    let body = match tab {
        0 => card(None, general).key("details-general"),
        2 => col()
            .w_full()
            .gap(8.0)
            .child(
                card(
                    None,
                    vec![setting(
                        "Test page",
                        "Rulers, color patches and a gray ramp.",
                        test,
                    )],
                )
                .key("details-maintenance"),
            )
            .child(muted_line(
                "details-later",
                "Nozzle check and head cleaning: later.",
            )),
        _ => card(None, page).key("details-page"),
    };
    // ── The header: state once, ink and connection on one line.
    let badge = prof.as_ref().map(|q| match q.status {
        opendtf_protocol::printers::Status::Stable => tag("STABLE", green()),
        opendtf_protocol::printers::Status::Beta => tag("BETA", accent()),
        opendtf_protocol::printers::Status::Alpha => alpha(),
    });
    let alpha_note = prof
        .as_ref()
        .is_some_and(|q| q.status == opendtf_protocol::printers::Status::Alpha)
        .then(|| "Alpha: check the first prints with Print a test page.".to_string());
    let one = profiles().len() < 2;
    let change = Button::new("Change…")
        .variant(ButtonVariant::Ghost)
        .disabled(one)
        .build(k)
        .help(if one {
            "This is the only profile for this printer so far.".to_string()
        } else {
            "Choose another profile for this printer.".to_string()
        })
        .key("escp-profile-change");
    let warn = st.state.warning().map(str::to_string).or_else(|| {
        let low: Vec<String> = st
            .inks
            .iter()
            .filter(|i| i.low || i.pct == 0)
            .map(|i| i.color.to_string())
            .collect();
        (!low.is_empty()).then(|| format!("Ink low: {}. Refill soon.", low.join(", ")))
    });
    let head = Head {
        name: p.name.clone(),
        badge,
        change: Some(change),
        state: st.state.label().to_string(),
        state_color: state_color(&st.state),
        warn,
        line: head_line(&st.inks, &[cur]),
        note: alpha_note,
    };
    let idr = id.clone();
    let footer = row()
        .w_full()
        .px(16.0)
        .py(12.0)
        .gap(8.0)
        .center_y()
        .child(
            Button::new("Remove printer")
                .variant(ButtonVariant::Danger)
                .on_press(move |s: &mut State| s.remove_escp_printer(&idr))
                .build(k)
                .key("escp-remove"),
        )
        .child(el().grow(1.0))
        .child(
            Button::new("Done")
                .variant(ButtonVariant::Contrast)
                .on_press(|s: &mut State| s.close_escp_details())
                .build(k)
                .key("escp-done"),
        );
    sheet(
        k,
        layer,
        "escp-details",
        head,
        &TABS,
        tab,
        |s: &mut State, i| s.set_details_tab(Kind::Epson, i),
        body,
        250.0,
        footer,
        |s: &mut State| s.close_escp_details(),
    );
    layer.extend(pops);
}

/// A setting row with a tag after its name.
fn setting_tagged(name: &str, t: El, help: &str, control: El) -> El {
    row()
        .w_full()
        .px(14.0)
        .py(9.0)
        .min_h(44.0)
        .gap(16.0)
        .center_y()
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(3.0)
                .child(name_with(name, t))
                .children((!help.is_empty()).then(|| {
                    text(help.to_string())
                        .font(CAPTION)
                        .color(muted())
                        .w_full()
                        .wrap()
                })),
        )
        .child(control)
}

/// The Print dialog with a printer on OpenDTF's driver.
pub fn print_dialog(s: &State, k: &Kit, layer: &mut Vec<El>) {
    let Some(d) = &s.escp.dialog else {
        return;
    };
    let Some(p) = s.escp_printer(&d.id) else {
        return;
    };
    let mut pops = Vec::new();
    let printer = crate::view::printer_row(s, k, &mut pops);
    let paper = row()
        .key("print-paper-row")
        .w_full()
        .gap(12.0)
        .center_y()
        .child(crate::view::label("Paper").grow(1.0))
        .child(text(p.paper_name()).font(type_::LABEL).color(txt()));
    let planned = s.escp_planned();
    let (job, blocker) = match planned.map(|p| &p.result) {
        Some(Ok(j)) => (Some(j), None),
        Some(Err(e)) => (None, Some(e.clone())),
        None => (None, None),
    };
    let preview = match job.and_then(|j| j.thumb.as_ref()) {
        Some(t) => row()
            .key("print-pages")
            .w_full()
            .padding(12.0)
            .radius(8.0)
            .fill(c(0x121419))
            .border(1.0, crate::view_kit::line())
            .center()
            .child(
                el().size(96.0, 124.0)
                    .role("img")
                    .label("Page 1")
                    .child(el().w_full().h_full().pixels_fit(t, SurfaceFit::Fit)),
            ),
        None if blocker.is_none() && job.is_none() => col()
            .w_full()
            .gap(10.0)
            .child(crate::view::label("Making the job…"))
            .child(Progress::new(None).build(k)),
        None => el(),
    };
    let kv = |a: &str, b: String| {
        row()
            .w_full()
            .gap(16.0)
            .child(
                text(a.to_string())
                    .font(type_::LABEL)
                    .color(muted())
                    .grow(1.0),
            )
            .child(text(b).font(type_::LABEL).color(txt()))
    };
    let summary = job.map(|j| {
        let ml = j.ink_ml();
        let total: f64 = ml.iter().sum();
        let secs = j.seconds();
        col()
            .key("print-escp-summary")
            .w_full()
            .gap(6.0)
            .child(text("1 page · 100%").font(type_::LABEL).color(txt()))
            .child(kv(
                "Orientation",
                if p.mirror {
                    "Mirrored for transfer".into()
                } else {
                    "Not mirrored (reads as on screen)".into()
                },
            ))
            .child(kv("Passes", "2 · interleaved".into()))
            .child(kv("Resolution", "360 × 360 dpi · 3 drops".into()))
            .child(kv("Color", crate::escp_ui::color_name(p)))
            .child(kv(
                "Estimated time",
                if secs < 60.0 {
                    format!("≈ {:.0} s", secs.max(1.0))
                } else {
                    format!("≈ {:.0} min", secs / 60.0)
                },
            ))
            .child(kv("Ink", format!("≈ {total:.2} ml")))
            .child(
                text(format!(
                    "K {:.2} · C {:.2} · M {:.2} · Y {:.2} ml",
                    ml[0], ml[1], ml[2], ml[3]
                ))
                .font(CAPTION)
                .color(muted()),
            )
            .children(s.sheet_wants_white().then(|| {
                text("No white ink on this printer")
                    .font(CAPTION)
                    .color(muted())
            }))
            .child(
                text("Paper loaded in the printer?")
                    .font(type_::LABEL)
                    .color(txt()),
            )
    });
    let red = blocker.map(|b| {
        text(b)
            .key("print-blocker")
            .role("alert")
            .font(type_::LABEL)
            .color(c(0xf06b6b))
            .w_full()
            .wrap()
    });
    let blocked = s.escp_print_blocked();
    let warn_el = match (blocked.clone(), s.escp_print_warning()) {
        (Some(b), _) => Some(
            text(b)
                .key("print-escp-offline")
                .role("alert")
                .font(type_::LABEL)
                .color(c(0xf06b6b))
                .w_full()
                .wrap(),
        ),
        (None, Some(w)) => Some(
            text(w.to_string())
                .key("print-escp-warning")
                .role("alert")
                .font(type_::LABEL)
                .color(amber())
                .w_full()
                .wrap(),
        ),
        _ => None,
    };
    let can = job.is_some() && !s.escp.sending && blocked.is_none();
    let actions = row()
        .w_full()
        .px(16.0)
        .py(12.0)
        .gap(8.0)
        .justify_end()
        .child(
            Button::new("Cancel")
                .variant(ButtonVariant::Ghost)
                .on_press(|s: &mut State| s.close_escp_print())
                .build(k)
                .key("print-cancel"),
        )
        .child(
            Button::new("Print")
                .variant(ButtonVariant::Contrast)
                .disabled(!can)
                .on_press(|s: &mut State| s.confirm_escp_print())
                .build(k)
                .key("print-go"),
        );
    Dialog::new("print-confirm", "Print this sheet?")
        .description("Prints with OpenDTF's own driver for this printer.")
        .width(520.0)
        .fit()
        .body_padded(true)
        .open(true)
        .on_close(|s: &mut State| s.close_escp_print())
        .child(
            col()
                .w_full()
                .gap(12.0)
                .children(printer)
                .child(paper)
                .child(preview)
                .children(summary)
                .children(warn_el)
                .children(red),
        )
        .footer(actions)
        .build(k, layer);
    layer.extend(pops);
}
