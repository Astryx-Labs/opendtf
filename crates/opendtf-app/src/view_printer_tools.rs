//! The first launch's "Welcome to OpenDTF" (which printer do you use?)
//! and Settings › General › Printer tools. See [`crate::printer_tools`].

use rune::tok::type_;
use rune::{Cursor, El, Tx, col, el, row, text};
use rune_kit::{Button, ButtonVariant, Checkbox, ControlSize, Dialog, Kit};

use crate::State;
use crate::view::{c, muted, txt};
use crate::view_kit::{BODY, CAPTION};
use crate::view_prefs::{card, card_note, card_title, setting, switch};

fn accent() -> rune::Color {
    c(0x4c8dff)
}
fn amber() -> rune::Color {
    c(0xe5b94e)
}

/// What a welcome card picks: a printer model, or no printer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WelcomeCard {
    Printer(opendtf_protocol::model::PrinterModel),
    NoPrinter,
}

impl WelcomeCard {
    /// The cards, left to right.
    pub const ALL: [WelcomeCard; 3] = [
        WelcomeCard::Printer(opendtf_protocol::model::PrinterModel::Pro),
        WelcomeCard::Printer(opendtf_protocol::model::PrinterModel::Original),
        WelcomeCard::NoPrinter,
    ];

    fn key(self) -> &'static str {
        match self {
            WelcomeCard::Printer(opendtf_protocol::model::PrinterModel::Pro) => "welcome-pro",
            WelcomeCard::Printer(opendtf_protocol::model::PrinterModel::Original) => {
                "welcome-m1630"
            }
            WelcomeCard::Printer(_) => "welcome-file",
            WelcomeCard::NoPrinter => "welcome-no",
        }
    }

    fn title(self) -> &'static str {
        match self {
            WelcomeCard::Printer(m) => m.label(),
            WelcomeCard::NoPrinter => "No printer",
        }
    }

    fn tag(self) -> &'static str {
        match self {
            WelcomeCard::Printer(m) => m.status_tag(),
            WelcomeCard::NoPrinter => "DESIGN AND EXPORT",
        }
    }

    fn body(self) -> &'static str {
        match self {
            WelcomeCard::Printer(opendtf_protocol::model::PrinterModel::Pro) => {
                "Lancelot M1630 Pro. Printing, maintenance, white ink and start-up."
            }
            WelcomeCard::Printer(opendtf_protocol::model::PrinterModel::Original) => {
                "The original (non-Pro) M1630. Tested on a real M1630 by its owner; print \
                 quality is still being fine-tuned."
            }
            WelcomeCard::Printer(m) => m.printer().name.as_str(),
            WelcomeCard::NoPrinter => {
                "Knockouts, halftones, nesting, export, proofs and pricing. No printer menus or \
                 driver."
            }
        }
    }
}

impl State {
    /// The welcome card shown as chosen.
    pub fn welcome_card(&self) -> Option<WelcomeCard> {
        self.welcome.map(|yes| {
            if yes {
                WelcomeCard::Printer(self.welcome_model)
            } else {
                WelcomeCard::NoPrinter
            }
        })
    }

    /// Choose a welcome card (it takes effect on Continue).
    pub fn welcome_choose(&mut self, c: WelcomeCard) {
        match c {
            WelcomeCard::Printer(m) => {
                self.welcome = Some(true);
                self.welcome_model = m;
            }
            WelcomeCard::NoPrinter => self.welcome = Some(false),
        }
    }

    /// Arrow keys between the welcome cards.
    pub fn welcome_step(&mut self, d: i32) {
        let Some(cur) = self.welcome_card() else {
            return;
        };
        let i = WelcomeCard::ALL.iter().position(|c| *c == cur).unwrap_or(0) as i32;
        let n = WelcomeCard::ALL.len() as i32;
        self.welcome_choose(WelcomeCard::ALL[(i + d).clamp(0, n - 1) as usize]);
    }
}

/// One of the big choices: a radio mark, the title, its tag and what you get.
fn choice(card: WelcomeCard, on: bool) -> El {
    let mark = el().size(18.0, 18.0).radius(9.0).border(
        if on { 5.0 } else { 1.5 },
        if on { accent() } else { c(0x4a505c) },
    );
    let tag_color = match card {
        WelcomeCard::Printer(m) if m.untested() => amber(),
        WelcomeCard::Printer(_) => c(0x5fd08a),
        WelcomeCard::NoPrinter => muted(),
    };
    col()
        .key(card.key())
        .role("radio")
        .label(card.title().to_string())
        .focusable(true)
        .grow(1.0)
        .min_w(0.0)
        .padding(16.0)
        .gap(8.0)
        .radius(12.0)
        .fill(if on { c(0x1c2638) } else { c(0x1d2027) })
        .border(
            if on { 2.0 } else { 1.0 },
            if on { accent() } else { c(0x2e333d) },
        )
        .hover(if on { c(0x1f2a3e) } else { c(0x23272f) })
        .cursor(Cursor::Pointer)
        .child(mark)
        .child(
            text(card.title().to_string())
                .font(type_::TITLE)
                .color(txt())
                .w_full()
                .wrap(),
        )
        .child(
            text(card.tag().to_string())
                .font(CAPTION)
                .color(tag_color)
                .w_full(),
        )
        .child(
            text(card.body().to_string())
                .font(BODY)
                .color(muted())
                .w_full()
                .wrap(),
        )
        .on_press(move |s: &mut State| s.welcome_choose(card))
        .on_key_preview(|s: &mut State, ev: &rune::KeyEvent, tx: &mut Tx| {
            let d = match ev.key {
                rune::Key::Right | rune::Key::Down => 1,
                rune::Key::Left | rune::Key::Up => -1,
                _ => return false,
            };
            s.welcome_step(d);
            if let Some(c) = s.welcome_card() {
                tx.focus(c.key().to_string(), false);
            }
            true
        })
}

/// What the welcome dialog's update checkbox does.
fn updates_help() -> El {
    text(
        "New stable releases download in the background and install when you restart \
                 or quit. Never while printing. Change it in Settings › Updates."
            .to_string(),
    )
    .font(CAPTION)
    .color(muted())
    .w_full()
    .wrap()
    .pl(28.0)
    .key("welcome-updates-help")
}

/// "Welcome to OpenDTF": shown once, on a new install's first launch. The
/// printer question, then "Keep OpenDTF up to date automatically" (on).
pub fn welcome(s: &State, k: &Kit, layer: &mut Vec<El>) {
    // The onboarding asks this itself.
    if s.onboard.is_some() {
        return;
    }
    let Some(chosen) = s.welcome_card() else {
        return;
    };
    let mut cards = row().w_full().gap(12.0);
    for card in WelcomeCard::ALL {
        cards = cards.child(choice(card, card == chosen));
    }
    let body = col()
        .w_full()
        .gap(18.0)
        .child(
            text("Which printer do you use?".to_string())
                .font(type_::TITLE)
                .color(txt())
                .key("welcome-question"),
        )
        .child(
            text(
                "OpenDTF can drive these printers directly. If you only design and export files \
                 for another printer or a transfer vendor, you won't need the printer tools."
                    .to_string(),
            )
            .font(BODY)
            .color(muted())
            .w_full()
            .wrap(),
        )
        .child(cards)
        .child(el().w_full().h(1.0).fill(c(0x2e333d)))
        .child(
            col()
                .w_full()
                .gap(4.0)
                .child(
                    Checkbox::new(s.welcome_updates)
                        .label("Keep OpenDTF up to date automatically".to_string())
                        .on_toggle(|s: &mut State| s.welcome_updates = !s.welcome_updates)
                        .build(k)
                        .key("welcome-updates"),
                )
                .child(updates_help()),
        );
    let footer = row()
        .w_full()
        .gap(16.0)
        .center_y()
        .child(
            text("You can change these anytime in Settings.".to_string())
                .font(CAPTION)
                .color(muted())
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .wrap(),
        )
        .child(
            Button::new("Continue")
                .variant(ButtonVariant::Contrast)
                .on_press(|s: &mut State| s.answer_welcome())
                .build(k)
                .key("welcome-continue"),
        );
    Dialog::new("welcome", "Welcome to OpenDTF")
        .width(720.0)
        .fit()
        .body_padded(true)
        .open(true)
        // A click beside the dialog never answers it; Esc or the close
        // button closes it without choosing a printer (asked when one
        // connects).
        .click_outside(false)
        .on_close(|s: &mut State| s.close_welcome())
        .child(body)
        .footer(footer)
        .build(k, layer);
}

/// A row with a status dot, a title, help, an optional note under it and the
/// action.
fn status_row(
    key: &'static str,
    dot: rune::Color,
    title: &str,
    help: &str,
    note: Option<&str>,
    action: Option<El>,
) -> El {
    row()
        .key(key)
        .w_full()
        .px(18.0)
        .py(12.0)
        .gap(14.0)
        .center_y()
        .child(el().size(8.0, 8.0).radius(4.0).fill(dot))
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(3.0)
                .child(
                    text(title.to_string())
                        .font(BODY)
                        .color(txt())
                        .w_full()
                        .wrap(),
                )
                .children((!help.is_empty()).then(|| {
                    text(help.to_string())
                        .font(CAPTION)
                        .color(muted())
                        .w_full()
                        .wrap()
                }))
                .children(note.map(|n| {
                    text(n.to_string())
                        .font(CAPTION)
                        .color(amber())
                        .w_full()
                        .wrap()
                        .key("prefs-tools-driver-note")
                })),
        )
        .children(action)
}

/// "Install driver…" (also after closing Colorbox by hand).
pub fn install_driver_button(k: &Kit, key: &'static str) -> El {
    use crate::driver::{self, Target};
    let mut b = Button::new("Install driver…")
        .variant(ButtonVariant::Neutral)
        .control_size(ControlSize::Small);
    if driver::can_switch() {
        b = b.on_press(|s: &mut State| s.switch_driver(Target::OpenDtf));
    } else {
        b = b.disabled(true);
    }
    b.build(k).key(key)
}

/// "Close Colorbox and install driver…": asks first ([`close_colorbox_dialog`]).
pub fn close_colorbox_button(k: &Kit, key: &'static str) -> El {
    let mut b = Button::new("Close Colorbox and install driver…")
        .variant(ButtonVariant::Contrast)
        .control_size(ControlSize::Small);
    if crate::driver::can_switch() {
        b = b.on_press(|s: &mut State| s.ask_close_colorbox());
    } else {
        b = b.disabled(true);
    }
    b.build(k).key(key)
}

/// Windows: OpenDTF's USB driver isn't the printer's yet (it was left out
/// in the installer, or the printer still uses the Lancelot driver), or
/// Colorbox holds the printer. See [`crate::driver::tools_row`].
pub(crate) fn windows_driver_row(k: &Kit) -> Option<El> {
    use crate::driver::{self, RowAction};
    if !driver::shown() {
        return None;
    }
    let r = driver::tools_row(&driver::snapshot())?;
    let action = match r.action {
        RowAction::None => None,
        RowAction::Install => Some(install_driver_button(k, "prefs-tools-install-driver")),
        RowAction::CloseColorbox => Some(
            row()
                .gap(8.0)
                .center_y()
                .child(close_colorbox_button(k, "prefs-tools-close-colorbox"))
                .child(install_driver_button(k, "prefs-tools-install-driver")),
        ),
    };
    Some(status_row(
        "prefs-tools-driver",
        if r.ok { c(0x5cb85c) } else { amber() },
        &r.title,
        &r.help,
        r.note.as_deref(),
        action,
    ))
}

/// "Close Colorbox?": OpenDTF closes Colorbox only after this.
pub fn close_colorbox_dialog(s: &State, k: &Kit, layer: &mut Vec<El>) {
    if !s.driver_close_confirm {
        return;
    }
    let body = col().w_full().gap(10.0).child(
        text(
            "If Colorbox is printing or has unsaved work, finish or save it first. OpenDTF will \
             close Colorbox and its printer driver helper, then install its own driver (Windows \
             asks for permission). You can switch back to Colorbox anytime in Settings › \
             M1630."
                .to_string(),
        )
        .font(BODY)
        .color(txt())
        .w_full()
        .wrap(),
    );
    let actions = row()
        .w_full()
        .gap(8.0)
        .justify_end()
        .child(
            Button::new("Cancel")
                .variant(ButtonVariant::Ghost)
                .on_press(|s: &mut State| s.dismiss_close_colorbox())
                .build(k)
                .key("colorbox-close-cancel"),
        )
        .child(
            Button::new("Close Colorbox and install")
                .variant(ButtonVariant::Danger)
                .on_press(|s: &mut State| s.confirm_close_colorbox())
                .build(k)
                .key("colorbox-close-go"),
        );
    Dialog::new("colorbox-close", "Close Colorbox?")
        .width(480.0)
        .fit()
        .body_padded(true)
        .open(true)
        .on_close(|s: &mut State| s.dismiss_close_colorbox())
        .child(body)
        .footer(actions)
        .build(k, layer);
}

/// Linux: no udev rule lets you open the built-in printers without sudo.
/// "Set up USB access…" writes one through pkexec (polkit asks for the
/// password); without pkexec, the one command to run. The rule text is
/// shown either way.
pub(crate) fn linux_udev_row(k: &Kit) -> Option<El> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let st = crate::udev::status();
    if st.missing.is_empty() {
        return None;
    }
    let ids = crate::udev::required_ids();
    let pk = crate::udev::pkexec().is_some();
    let action = if pk {
        let mut b = Button::new(if st.running {
            "Setting up…"
        } else {
            "Set up USB access…"
        })
        .variant(ButtonVariant::Contrast)
        .control_size(ControlSize::Small);
        if st.running {
            b = b.disabled(true);
        } else {
            b = b.on_press(|s: &mut State| s.setup_usb_access());
        }
        b.build(k).key("prefs-tools-udev-setup")
    } else {
        let cmd = crate::udev::command(&ids);
        Button::new("Copy command")
            .variant(ButtonVariant::Neutral)
            .control_size(ControlSize::Small)
            .on_press(move |s: &mut State, tx: &mut Tx| {
                tx.copy(cmd.clone());
                s.message =
                    Some("Copied. Paste it into a terminal, then replug the printer.".into());
            })
            .build(k)
            .key("prefs-tools-udev-copy")
    };
    let help = if pk {
        "So OpenDTF can reach your printers without sudo. Your system asks for your password \
         once. The rule it adds:"
    } else {
        "So OpenDTF can reach your printers without sudo. Run this in a terminal (it asks for \
         your password), then unplug and replug the printer:"
    };
    let details = if pk {
        crate::udev::rule_text(&ids)
            .lines()
            .filter(|l| !l.starts_with('#'))
            .collect::<Vec<_>>()
            .join("\n")
    } else {
        crate::udev::command(&ids)
    };
    Some(
        col()
            .key("prefs-tools-udev")
            .w_full()
            .child(status_row(
                "prefs-tools-udev-row",
                amber(),
                "Linux: USB access for your printers isn't set up.",
                help,
                st.note.as_deref(),
                Some(action),
            ))
            .child(
                row().w_full().px(18.0).pb(12.0).child(
                    text(details)
                        .font(crate::view_kit::NUM)
                        .color(txt())
                        .w_full()
                        .wrap()
                        .selectable(true),
                ),
            ),
    )
}

/// Settings › General › Printer tools.
pub fn page(s: &State, k: &Kit) -> Vec<El> {
    let on = s.printer_tools();
    let mut rows = vec![setting(
        "I print on a Lancelot M1630 or M1630 Pro",
        "Off: design and export only.",
        switch(
            k,
            "prefs-printer-tools",
            "I print on a Lancelot M1630 or M1630 Pro",
            on,
            |s: &mut State| {
                let on = !s.printer_tools();
                s.set_printer_tools(on);
            },
        ),
    )];
    if on {
        rows.extend(windows_driver_row(k));
        rows.extend(linux_udev_row(k));
    }
    let mut out = vec![card(Some(card_title("Printer tools")), rows)];
    out.push(if on {
        card(
            Some(card_title("When you turn it off")),
            vec![card_note(
                "The printer menus, status, Print sheet and the queue are hidden and OpenDTF lets \
                 go of the printer. It can only be turned off while the printer is idle. Your \
                 printer settings and the queue are kept.",
            )],
        )
    } else {
        card(
            Some(card_title("When you turn it on")),
            vec![
                card_note(
                    "The printer menus come back right away and OpenDTF starts looking for the \
                 printer. Your earlier printer settings are still there.",
                )
                .key("prefs-tools-when-on"),
            ],
        )
    });
    out
}
