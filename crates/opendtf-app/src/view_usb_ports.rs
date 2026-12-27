//! Settings › Printers › M1630 › USB driver › Ports… (Windows, advanced) and the
//! "new USB port" dialog. The logic is [`crate::usb_ports`].

use rune::tok::type_;
use rune::{El, col, el, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Dialog, Kit};

use crate::State;
use crate::usb_ports::{self, NewPort, PortUse, Status};
use crate::view::{c, muted, txt};
use crate::view_kit::{BODY, CAPTION, GROUP, Segmented};
use crate::view_prefs::{card, card_note, card_title, setting, switch};

fn green() -> rune::Color {
    c(0x4cc38a)
}
fn amber() -> rune::Color {
    c(0xe5b94e)
}

fn badge(t: &str) -> El {
    row()
        .px(8.0)
        .py(2.0)
        .radius(999.0)
        .fill(c(0x23272f))
        .child(text(t.to_string()).font(CAPTION).color(muted()))
}

/// The USB ports card (shown with the USB driver card).
pub fn card_el(s: &State, k: &Kit) -> El {
    let u = &s.prefs.prefs.usb_ports;
    let on = u.on;
    let title = row()
        .w_full()
        .gap(10.0)
        .center_y()
        .child(card_title("USB ports"))
        .child(badge("Advanced · Windows only"));
    let mut rows = vec![setting(
        "Assign USB ports to OpenDTF and Colorbox",
        if on {
            "Move the cable to choose the software. Every port the printer has used is listed."
        } else {
            "Windows keeps a separate driver for each USB port the printer has used. Turn this on \
             to pick which ports print with OpenDTF and which with Colorbox; then you just move \
             the cable, with no switching. Off: any port works, and the driver switch above \
             applies to the port the printer is in."
        },
        switch(
            k,
            "usb-ports-on",
            "Assign USB ports",
            on,
            move |s: &mut State| s.set_usb_ports_on(!on),
        ),
    )];
    if !on {
        return card(Some(title), rows);
    }
    let snap = usb_ports::snapshot();
    match snap.ports {
        None => rows.push(card_note(if snap.querying {
            "Looking for the printer's ports…"
        } else {
            "Windows didn't list the printer's ports yet."
        })),
        Some(ports) if ports.is_empty() => rows.push(card_note(
            "The printer hasn't been plugged into this PC yet. Plug it in and its port shows \
             up here.",
        )),
        Some(ports) => {
            let head = |t: &str, w: Option<f32>| {
                let e = text(t.to_uppercase()).font(GROUP).color(muted());
                match w {
                    Some(w) => e.w(w),
                    None => e.grow(1.0).shrink().min_w(0.0),
                }
            };
            let mut list = col().w_full().px(18.0).py(6.0).child(
                row()
                    .w_full()
                    .gap(12.0)
                    .py(6.0)
                    .child(head("Port", Some(200.0)))
                    .child(head("Driver now", Some(150.0)))
                    .child(head("Status", None))
                    .child(head("Use for", Some(180.0))),
            );
            for (i, p) in ports.iter().enumerate() {
                let role = u.role(&p.path);
                let st = usb_ports::status(role, p);
                let where_ = if p.present {
                    "printer here now".to_string()
                } else {
                    "not plugged in".to_string()
                };
                let (status_text, status_col) = match (st, role) {
                    (Status::NotSet, _) => ("Not set".to_string(), muted()),
                    (Status::Ready, Some(r)) => (format!("✓ Ready for {}", r.label()), green()),
                    (Status::Changed, _) => ("Driver doesn't match".to_string(), amber()),
                    (Status::WhenPlugged, _) => ("Set when plugged in here".to_string(), muted()),
                    (Status::Ready, None) => (String::new(), muted()),
                };
                let path = p.path.clone();
                let mut status_cell = row()
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0)
                    .gap(8.0)
                    .center_y()
                    .child(
                        text(status_text)
                            .font(CAPTION)
                            .color(status_col)
                            .max_lines(2)
                            .wrap()
                            .shrink()
                            .min_w(0.0)
                            .key(format!("usb-port-status-{i}")),
                    );
                if st == Status::Changed {
                    let path = path.clone();
                    status_cell = status_cell.child(
                        Button::new("Fix…")
                            .variant(ButtonVariant::Contrast)
                            .control_size(ControlSize::Small)
                            .disabled(!crate::driver::can_switch())
                            .on_press(move |s: &mut State| s.fix_port(&path))
                            .build(k)
                            .key(format!("usb-port-fix-{i}")),
                    );
                }
                let pick_path = path.clone();
                let seg = Segmented::new(
                    format!("usb-port-use-{i}"),
                    &["OpenDTF", "Colorbox"],
                    role.map(|r| (r == PortUse::Colorbox) as usize),
                    move |s: &mut State, v| {
                        s.set_port_use(
                            &pick_path,
                            if v == 0 {
                                PortUse::OpenDtf
                            } else {
                                PortUse::Colorbox
                            },
                        )
                    },
                )
                .build()
                .w(180.0);
                list = list.child(el().w_full().h(1.0).fill(c(0x262a33))).child(
                    row()
                        .key(format!("usb-port-row-{i}"))
                        .w_full()
                        .gap(12.0)
                        .py(10.0)
                        .center_y()
                        .child(
                            col()
                                .w(200.0)
                                .gap(2.0)
                                .child(text(p.label.clone()).font(type_::LABEL).color(txt()))
                                .child(text(where_).font(CAPTION).color(if p.present {
                                    green()
                                } else {
                                    muted()
                                })),
                        )
                        .child(
                            text(usb_ports::short_kind(&p.kind))
                                .font(BODY)
                                .color(if st == Status::Changed {
                                    amber()
                                } else {
                                    txt()
                                })
                                .w(150.0)
                                .max_lines(1),
                        )
                        .child(status_cell)
                        .child(seg),
                );
            }
            rows.push(list);
        }
    }
    let rule = match u.new_port {
        NewPort::Ask => 0,
        NewPort::OpenDtf => 1,
        NewPort::Colorbox => 2,
    };
    rows.push(setting(
        "When the printer is on a new port",
        "A port it has never used, including any port on a USB hub. Windows usually gives a new \
         port Lancelot's driver.",
        Segmented::new(
            "usb-ports-new",
            &["Ask me", "OpenDTF", "Colorbox"],
            Some(rule),
            |s: &mut State, v| {
                s.set_prefs(|p| {
                    p.usb_ports.new_port = match v {
                        1 => NewPort::OpenDtf,
                        2 => NewPort::Colorbox,
                        _ => NewPort::Ask,
                    }
                })
            },
        )
        .build()
        .w(260.0),
    ));
    rows.push(card_note(
        "Changing a port's driver needs administrator approval (Windows asks), and only that \
         port changes. OpenDTF checks the ports while it runs and tells you if Windows changed \
         one. A Colorbox port needs Lancelot's driver installed on this PC (Colorbox installs \
         it); OpenDTF doesn't include it.",
    ));
    card(Some(title), rows)
}

/// "The printer is on a new USB port": which program it's for.
pub fn new_port_dialog(s: &State, k: &Kit, layer: &mut Vec<El>) {
    let Some(path) = s.port_prompt.clone() else {
        return;
    };
    let ports = usb_ports::snapshot().ports.unwrap_or_default();
    let port = ports.iter().find(|p| p.path.eq_ignore_ascii_case(&path));
    let label = port.map_or("a new USB port".to_string(), |p| p.label.clone());
    let now = match port.map(|p| &p.kind) {
        Some(crate::driver::DriverKind::Lancelot) => {
            "Windows gave it Lancelot's driver, so right now Colorbox can print on it and \
             OpenDTF can't."
        }
        Some(crate::driver::DriverKind::OpenDtf) => {
            "It already has OpenDTF's driver, so OpenDTF can print on it now."
        }
        _ => "Windows hasn't given it either program's driver.",
    };
    let choice = |title: &str, help: &str, key: &str, u: PortUse| {
        let p = path.clone();
        Button::new(format!("{title}: {help}"))
            .variant(if u == PortUse::OpenDtf {
                ButtonVariant::Contrast
            } else {
                ButtonVariant::Neutral
            })
            .on_press(move |s: &mut State| s.set_port_use(&p, u))
            .build(k)
            .key(key.to_string())
    };
    let body = col()
        .w_full()
        .gap(12.0)
        .child(
            text(format!(
                "This is the first time the printer is plugged into {label} on this PC. {now}"
            ))
            .font(BODY)
            .color(txt())
            .w_full()
            .wrap(),
        )
        .child(
            text("Use this port for".to_string())
                .font(type_::LABEL)
                .color(txt()),
        )
        .child(choice(
            "OpenDTF",
            "installs OpenDTF's driver on this port only",
            "usb-new-opendtf",
            PortUse::OpenDtf,
        ))
        .child(choice(
            "Colorbox",
            "keeps Lancelot's driver here",
            "usb-new-colorbox",
            PortUse::Colorbox,
        ))
        .child(
            text(
                "Windows asks for administrator approval before a driver changes. Your other \
                 ports stay as they are. Change it later in Settings › Printers › M1630 › \
                 USB ports."
                    .to_string(),
            )
            .font(CAPTION)
            .color(muted())
            .w_full()
            .wrap(),
        );
    let actions = row().w_full().justify_end().child(
        Button::new("Decide later")
            .variant(ButtonVariant::Ghost)
            .on_press(|s: &mut State| s.port_prompt_later())
            .build(k)
            .key("usb-new-later"),
    );
    Dialog::new("usb-new-port", "The printer is on a new USB port")
        .width(520.0)
        .fit()
        .body_padded(true)
        .open(true)
        .on_close(|s: &mut State| s.port_prompt_later())
        .child(body)
        .footer(actions)
        .build(k, layer);
}
