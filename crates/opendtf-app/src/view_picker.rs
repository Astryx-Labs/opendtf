//! The toolbar's printer control for several printers (board 42): the
//! printer picker (the chosen printer's dot, name, state and ink; ▾ for
//! every printer and the chosen one's actions), the M1630's moves beside it
//! when it's chosen, the job's controls while printing, then Preflight and
//! Print sheet. The printer group keeps one width, so Preflight and Print
//! sheet never move.

use rune::tok::type_;
use rune::{Cursor, El, col, el, row, text};
use rune_kit::{Kit, Placement, Popover};

use crate::escp_ui::Ink;
use crate::picker::{Entry, Group, Tone};
use crate::view::{QUICK_TIP, bar_seg, c, muted, txt};
use crate::{PrintFlow, State, icons, print};

/// How much room the toolbar has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fit {
    /// Name · state · ink.
    Wide,
    /// Name and ink; the state is in the dot and the tooltip.
    Medium,
    /// Dot and short name; Print sheet reads "Print"; the M1630's moves
    /// fold into the ▾ menu.
    Narrow,
}

impl Fit {
    pub fn of(win_w: f32) -> Fit {
        // Before the first layout (0), and in headless renders: wide.
        if win_w <= 1.0 || win_w >= 1280.0 {
            Fit::Wide
        } else if win_w >= 1060.0 {
            Fit::Medium
        } else {
            Fit::Narrow
        }
    }

    /// The printer group's width: the M1630's with its moves.
    fn group_w(self) -> f32 {
        match self {
            Fit::Wide => 400.0,
            Fit::Medium => 300.0,
            Fit::Narrow => 160.0,
        }
    }
}

/// The M1630's four moves (with their separators), points.
const MOVES_W: f32 = 1.0 + 32.0 + 1.0 + 30.0 + 30.0 + 1.0 + 32.0;
/// One job control (pause, clean, stop) with its separator.
const CONTROL_W: f32 = 35.0;
/// Print sheet's fixed width ("Add to queue" fits without a shift).
const PRINT_W: [f32; 2] = [112.0, 64.0];

fn tone(t: Tone) -> rune::Color {
    c(t.rgb())
}

/// Ink bars, C M Y K, small.
fn ink_bars(inks: &[Ink]) -> El {
    let color = |ch: char| {
        c(match ch {
            'C' => 0x3fb8e8,
            'M' => 0xe0479e,
            'Y' => 0xe8d23f,
            _ => 0xcfd3da,
        })
    };
    row()
        .gap(2.0)
        .role("img")
        .label(
            inks.iter()
                .map(|i| format!("{} {}%", i.color, i.pct))
                .collect::<Vec<_>>()
                .join(", "),
        )
        .children(inks.iter().map(|i| {
            let h = 13.0 * (i.pct as f32 / 100.0).clamp(0.0, 1.0);
            col()
                .size(4.0, 13.0)
                .radius(1.0)
                .fill(c(0x3a404c))
                .justify_end()
                .child(el().w(4.0).h(h).fill(color(i.color)))
        }))
}

/// The picker: dot, name (· state), ink, ▾; a thin progress line while it
/// prints. `w` is its width.
fn picker_chip(s: &State, e: &Entry, fit: Fit, w: f32) -> El {
    let progress = s
        .printing_progress()
        .filter(|(k, _)| *k == e.key)
        .and_then(|(_, p)| p);
    let name = if fit == Fit::Narrow {
        &e.short
    } else {
        &e.name
    };
    let help = format!(
        "Printer: {} · {}. Click to choose another printer.",
        e.name, e.state
    );
    let mut chip = row()
        .key("printer-menu")
        .role("button")
        .label(format!("Printer: {} · {}", e.name, e.state))
        .w(w)
        .h(30.0)
        .pl(10.0)
        .pr(8.0)
        .gap(7.0)
        .center_y()
        .cursor(Cursor::Pointer)
        .hover_fill(c(0x2f3540))
        .child(el().size(8.0, 8.0).radius(4.0).fill(tone(e.tone)))
        // The state gives way before the name.
        .child({
            let t = text(name.clone())
                .font(type_::LABEL)
                .color(txt())
                .max_lines(1);
            if fit == Fit::Wide {
                t
            } else {
                t.shrink().min_w(0.0)
            }
        });
    if fit == Fit::Wide {
        chip = chip
            .child(text("·").font(type_::LABEL).color(muted()))
            .child(
                text(e.state.clone())
                    .font(type_::LABEL)
                    .color(if e.tone == Tone::Good || e.tone == Tone::Quiet {
                        if e.tone == Tone::Good {
                            tone(e.tone)
                        } else {
                            muted()
                        }
                    } else {
                        tone(e.tone)
                    })
                    .max_lines(1)
                    .shrink()
                    .min_w(0.0),
            );
    }
    chip = chip.child(el().grow(1.0));
    if fit != Fit::Narrow && !e.inks.is_empty() {
        chip = chip.child(ink_bars(&e.inks));
    }
    chip = chip
        .child(rune::icon(&icons::CHEVRON, 12.0).color(muted()))
        .help(help)
        .help_delay(QUICK_TIP)
        .on_press(|s: &mut State| s.jog_open = !s.jog_open);
    if let Some(p) = progress {
        chip = chip.child(
            el().absolute(10.0, 26.0)
                .size(w - 20.0, 2.0)
                .radius(1.0)
                .fill(c(0x3a404c))
                .inert()
                .child(
                    el().size((w - 20.0) * p.clamp(0.0, 1.0), 2.0)
                        .radius(1.0)
                        .fill(c(0x4c8dff)),
                ),
        );
    }
    chip
}

/// One printer in the ▾ menu.
fn entry_row(i: usize, e: &Entry, chosen: bool, blocked: bool) -> El {
    let on = chosen || !blocked;
    let mut r = row()
        .key(format!("picker-{i}"))
        .role("menuitemradio")
        .label(format!("{} · {}", e.name, e.state))
        .w_full()
        .px(10.0)
        .py(6.0)
        .gap(9.0)
        .radius(6.0)
        .center_y()
        .child(
            text(if chosen { "✓" } else { "" })
                .font(type_::LABEL)
                .color(c(0x8cc3ff))
                .w(12.0),
        )
        .child(el().size(8.0, 8.0).radius(4.0).fill(tone(e.tone)))
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(1.0)
                .child(
                    text(e.name.clone())
                        .font(type_::LABEL)
                        .color(if on { txt() } else { muted() })
                        .max_lines(1),
                )
                .child(
                    text(e.line.clone())
                        .font(crate::view_kit::CAPTION)
                        .color(muted())
                        .max_lines(1),
                ),
        )
        .children((!e.inks.is_empty()).then(|| ink_bars(&e.inks)))
        .child(
            text(e.state.clone())
                .font(crate::view_kit::CAPTION)
                .color(if e.tone == Tone::Quiet {
                    muted()
                } else {
                    tone(e.tone)
                })
                .min_w(64.0)
                .max_lines(1),
        );
    if chosen {
        r = r.fill(c(0x1f3350));
    }
    if blocked && !chosen {
        r = r.help("A job is printing: choose another printer when it's done.".to_string());
    } else if !chosen {
        let key = e.key.clone();
        r = r
            .cursor(Cursor::Pointer)
            .hover_fill(c(0x262b35))
            .on_press(move |s: &mut State| s.choose_printer(key.clone()));
    }
    r
}

fn heading(t: &str) -> El {
    text(t.to_uppercase())
        .font(rune::TextStyle::new(10.5, 600.0))
        .color(c(0x7c838e))
        .px(10.0)
        .pt(6.0)
        .pb(2.0)
}

fn sep() -> El {
    el().w_full().h(1.0).fill(crate::view_kit::line()).my(5.0)
}

/// A plain menu item.
fn item(key: &'static str, title: &str, keys: &str, on: bool, f: fn(&mut State)) -> El {
    let mut r = row()
        .key(key)
        .role("menuitem")
        .label(title.to_string())
        .w_full()
        .h(30.0)
        .px(10.0)
        .radius(6.0)
        .center_y()
        .child(
            text(title.to_string())
                .font(type_::BODY)
                .color(if on { txt() } else { muted() }),
        )
        .child(el().grow(1.0))
        .child(text(keys.to_string()).font(type_::LABEL).color(muted()));
    if on {
        r = r
            .cursor(Cursor::Pointer)
            .hover_fill(c(0x262b35))
            .on_press(move |s: &mut State| {
                s.jog_open = false;
                f(s)
            });
    }
    r
}

/// Open Settings › Printers.
fn printer_settings(s: &mut State) {
    s.open_prefs();
    s.prefs_open_page(crate::prefs::Page::Printers);
}

/// The ▾ menu: every printer, then the chosen one's actions, then Add a
/// printer… and Printer settings….
fn menu_body(s: &State, k: &Kit) -> El {
    let entries = s.printer_entries();
    let chosen = s.chosen_entry();
    let blocked = s.printer_switch_blocked();
    let mut list = col().w_full().gap(1.0).padding(6.0);
    let mut i = 0;
    for g in [Group::Dtf, Group::Driver, Group::Computer] {
        let mine: Vec<&Entry> = entries.iter().filter(|e| e.group == g).collect();
        if mine.is_empty() {
            continue;
        }
        list = list.child(heading(g.title()));
        for e in mine {
            list = list.child(entry_row(i, e, e.key == chosen.key, blocked));
            i += 1;
        }
    }
    let actions = match chosen.group {
        // Today's printer menu, unchanged.
        Group::Dtf => crate::view::m1630_menu_body(s, k),
        Group::Driver => {
            let id = chosen
                .key
                .as_deref()
                .and_then(|k| k.strip_prefix(crate::escp_ui::SHEET_PREFIX))
                .unwrap_or("")
                .to_string();
            let idt = id.clone();
            let mut b = col().w_full().gap(1.0).px(6.0).child(heading(&chosen.name));
            if !chosen.inks.is_empty() {
                b = b.child(
                    row()
                        .key("picker-inks")
                        .w_full()
                        .px(10.0)
                        .py(4.0)
                        .gap(12.0)
                        .children(chosen.inks.iter().map(|i| {
                            text(format!("{} {} %", i.color, i.pct))
                                .font(crate::view_kit::CAPTION)
                                .color(if i.low || i.pct == 0 {
                                    tone(Tone::Warn)
                                } else {
                                    muted()
                                })
                        })),
                );
            }
            let sending = s.escp.sending;
            let mut test = row()
                .key("picker-test-page")
                .role("menuitem")
                .label("Print a test page")
                .w_full()
                .h(30.0)
                .px(10.0)
                .radius(6.0)
                .center_y()
                .child(
                    text("Print a test page")
                        .font(type_::BODY)
                        .color(if sending { muted() } else { txt() }),
                );
            if !sending {
                test = test
                    .cursor(Cursor::Pointer)
                    .hover_fill(c(0x262b35))
                    .on_press(move |s: &mut State| {
                        s.jog_open = false;
                        s.escp_test_page(&idt);
                    });
            }
            b.child(test).child(
                row()
                    .key("picker-details")
                    .role("menuitem")
                    .label("Details…")
                    .w_full()
                    .h(30.0)
                    .px(10.0)
                    .radius(6.0)
                    .center_y()
                    .cursor(Cursor::Pointer)
                    .hover_fill(c(0x262b35))
                    .child(text("Details…").font(type_::BODY).color(txt()))
                    .on_press(move |s: &mut State| {
                        s.jog_open = false;
                        printer_settings(s);
                        s.open_escp_details(&id);
                    }),
            )
        }
        Group::Computer => {
            let at = chosen
                .key
                .as_deref()
                .and_then(|k| s.sys_printers().iter().position(|p| p.name == k));
            col()
                .w_full()
                .gap(1.0)
                .px(6.0)
                .child(heading(&chosen.name))
                .child(
                    row()
                        .key("picker-details")
                        .role("menuitem")
                        .label("Details…")
                        .w_full()
                        .h(30.0)
                        .px(10.0)
                        .radius(6.0)
                        .center_y()
                        .cursor(Cursor::Pointer)
                        .hover_fill(c(0x262b35))
                        .child(text("Details…").font(type_::BODY).color(txt()))
                        .on_press(move |s: &mut State| {
                            s.jog_open = false;
                            printer_settings(s);
                            if let Some(i) = at {
                                s.open_sys_details(i);
                            }
                        }),
                )
        }
    };
    let footer = col()
        .w_full()
        .gap(1.0)
        .px(6.0)
        .pb(6.0)
        .child(item("picker-add", "Add a printer…", "", true, |s| {
            printer_settings(s);
            s.open_add_printer();
        }))
        .child(item(
            "picker-settings",
            "Printer settings…",
            "⌘,",
            true,
            printer_settings,
        ));
    col()
        .key("picker-menu")
        .w_full()
        .child(list)
        .child(sep())
        .child(actions)
        .child(sep())
        .child(footer)
}

/// The M1630's job controls while it prints: Pause, Clean, Stop (as today).
fn m1630_controls(s: &State) -> Vec<El> {
    let phase = s.print_flow.phase();
    let (pause_icon, pause_help, can_pause) = match phase {
        Some(print::Phase::Running) => (
            &icons::PAUSE,
            "Pause after the current pass (the head is capped after 1 min)",
            true,
        ),
        Some(print::Phase::Pausing) => (
            &icons::PLAY,
            "Pausing after this pass… (press to keep printing)",
            true,
        ),
        Some(print::Phase::Paused | print::Phase::PausedCapped) => {
            (&icons::PLAY, "Resume printing", true)
        }
        _ => (&icons::PAUSE, "Wait…", false),
    };
    let can_stop =
        phase.is_some_and(|p| !matches!(p, print::Phase::Canceling | print::Phase::Ended));
    let vsep = || el().w(1.0).h(18.0).fill(c(0x3a404c));
    let mut pause = bar_seg("pause", pause_help.to_string(), c(0x262b35), c(0x2f3540))
        .w(34.0)
        .px(9.0)
        .child(rune::icon(pause_icon, 16.0).color(if can_pause { txt() } else { muted() }));
    if can_pause {
        pause = pause
            .role("button")
            .label(pause_help)
            .cursor(Cursor::Pointer)
            .on_press(|s: &mut State| s.toggle_pause());
    }
    let mut stop = bar_seg(
        "cancel-print",
        "Stop printing…".to_string(),
        c(0x262b35),
        c(0x3a2626),
    )
    .w(34.0)
    .px(9.0)
    .child(rune::icon(&icons::STOP, 16.0).color(if can_stop { c(0xff8a7a) } else { muted() }));
    if can_stop {
        stop = stop
            .role("button")
            .label("Stop printing")
            .cursor(Cursor::Pointer)
            .on_press(|s: &mut State| s.request_cancel_print());
    }
    // Clean the head at the next safe point (after a pass, carriage home).
    let asked = s.clean_during_print_requested();
    let can_clean = !asked
        && matches!(s.print_flow, PrintFlow::Printing { .. })
        && matches!(phase, Some(print::Phase::Running | print::Phase::Pausing));
    let clean_help = if asked {
        "Head cleaning requested: after the current pass, with the carriage at home"
    } else {
        "Clean the head at the next safe point (≈ 45 s): after the current pass, park, cap, \
         clean, then go on. The film doesn't move, so the print stays in register."
    };
    let mut clean = bar_seg(
        "clean-print",
        clean_help.to_string(),
        c(0x262b35),
        c(0x2f3540),
    )
    .w(34.0)
    .px(9.0)
    .child(rune::icon(&icons::DROP, 16.0).color(if asked {
        c(0x5aa9ff)
    } else if can_clean {
        txt()
    } else {
        muted()
    }));
    if can_clean {
        clean = clean
            .role("button")
            .label("Clean the head at the next safe point")
            .cursor(Cursor::Pointer)
            .on_press(|s: &mut State| s.request_clean_during_print());
    }
    vec![vsep(), pause, vsep(), clean, vsep(), stop]
}

/// An Epson's Stop while it prints (no Pause: a stopped page ejects).
fn escp_stop(s: &State) -> Vec<El> {
    let stopping = s.escp_stopping();
    let mut stop = bar_seg(
        "cancel-print",
        if stopping {
            "Stopping: the page ends at the next pass and ejects".to_string()
        } else {
            "Stop printing (the page ends at the next pass and ejects)".to_string()
        },
        c(0x262b35),
        c(0x3a2626),
    )
    .w(34.0)
    .px(9.0)
    .child(rune::icon(&icons::STOP, 16.0).color(if stopping { muted() } else { c(0xff8a7a) }));
    if !stopping {
        stop = stop
            .role("button")
            .label("Stop printing")
            .cursor(Cursor::Pointer)
            .on_press(|s: &mut State| s.escp_stop());
    }
    vec![el().w(1.0).h(18.0).fill(c(0x3a404c)), stop]
}

/// The printer group: the picker and what sits beside it, at one width.
fn printer_group(s: &State, k: &Kit, layer: &mut Vec<El>, fit: Fit) -> El {
    let e = s.chosen_entry();
    let printing = s.printing_progress();
    let on_chosen = printing.as_ref().is_some_and(|(k, _)| *k == e.key);
    let side: Vec<El> = match e.group {
        Group::Dtf if s.print_flow.phase().is_some() => m1630_controls(s),
        // The moves fold into the ▾ menu when it's narrow.
        Group::Dtf if fit != Fit::Narrow => crate::view::quick_moves(s),
        Group::Driver if on_chosen && s.escp.active.is_some() => escp_stop(s),
        _ => Vec::new(),
    };
    let side_w = match (e.group, side.len()) {
        (_, 0) => 0.0,
        (Group::Dtf, 6) => 3.0 * CONTROL_W,
        (Group::Dtf, _) => MOVES_W,
        _ => CONTROL_W,
    };
    let w = fit.group_w();
    let chip = picker_chip(s, &e, fit, (w - side_w).max(60.0));
    let menu = Popover::new("jog-menu")
        .trigger(chip)
        .placement(Placement::BottomStart)
        .width(380.0)
        .child(menu_body(s, k))
        .open(s.jog_open)
        .on_close(|s: &mut State| s.jog_open = false)
        .build(k, layer);
    row()
        .key("printer-group")
        .w(w)
        .center_y()
        .fill(c(0x262b35))
        .clip_rounded(7.0)
        .child(menu)
        .children(side)
}

/// Print sheet (fixed width) and its ▾, after Preflight.
fn print_group(s: &State, k: &Kit, layer: &mut Vec<El>, fit: Fit) -> El {
    let check = crate::view::preflight_chip(s, k, layer, "before printing", "ready to print");
    let e = s.chosen_entry();
    let has_items = !s.items.is_empty();
    let idle = matches!(s.print_flow, PrintFlow::Idle);
    let free = idle && s.idle() && s.printing_progress().is_none();
    // The M1630 still on the Lancelot driver can't print (the others can).
    let blocked = s.driver_blocked().filter(|_| e.group == Group::Dtf);
    let can_print = has_items && blocked.is_none();
    let help = if !has_items {
        "Add artwork first".to_string()
    } else if let Some(b) = blocked {
        b.to_string()
    } else if free {
        format!("Print the sheet on the {} (⌘P) · ▾ for the queue", e.name)
    } else {
        "A job is printing: adds this sheet to the queue (⇧⌘P)".to_string()
    };
    let title = match (fit, free) {
        (Fit::Narrow, _) => "Print",
        (_, true) => "Print sheet",
        (_, false) => "Add to queue",
    };
    let mut print_seg = bar_seg(
        "print",
        help,
        if can_print { c(0xf2f3f5) } else { c(0x3a3f4a) },
        if can_print { c(0xfafbfc) } else { c(0x3a3f4a) },
    )
    .w(PRINT_W[usize::from(fit == Fit::Narrow)])
    .justify_center()
    .child(
        text(title)
            .font(type_::LABEL)
            .color(if can_print { c(0x111317) } else { muted() }),
    );
    if can_print {
        print_seg = print_seg
            .role("button")
            .label(title)
            .cursor(Cursor::Pointer)
            .on_press(|s: &mut State| {
                if s.idle() && s.printing_progress().is_none() {
                    s.request_print()
                } else {
                    s.add_to_queue()
                }
            });
    }
    let more = bar_seg(
        "print-more",
        "Add to queue, Print now, copies, another printer".to_string(),
        if can_print { c(0xdadde2) } else { c(0x343944) },
        if can_print { c(0xeceef1) } else { c(0x343944) },
    )
    .px(8.0)
    .border_sides([0.0, 0.0, 0.0, 1.0], c(0xb9bdc4))
    .role("button")
    .label("Print options")
    .cursor(Cursor::Pointer)
    .child(rune::icon(&icons::CHEVRON, 13.0).color(if can_print { c(0x111317) } else { muted() }))
    .on_press(|s: &mut State| s.jobs.ui.add_menu = !s.jobs.ui.add_menu);
    let more = crate::view_queue::print_menu(s, k, more, layer);
    row()
        .key("print-group")
        .center_y()
        .clip_rounded(7.0)
        .children(check)
        .child(print_seg)
        .child(more)
}

/// The control bar (top right).
pub fn control_bar(s: &State, k: &Kit, layer: &mut Vec<El>, win_w: f32) -> El {
    let fit = Fit::of(win_w);
    let bar = row()
        .key("control-bar")
        .gap(6.0)
        .padding(4.0)
        .radius(10.0)
        .fill(crate::view::bg_app())
        .border(1.0, c(0x2a2e37))
        .center_y();
    if !s.printer_tools() {
        // Design only: with no printers, Export… as today; with printers
        // on this computer or OpenDTF's driver, the picker (no DTF group)
        // beside Export… and Print sheet.
        if s.printer_entries().is_empty() {
            return crate::view::export_bar(s, k, layer);
        }
        return bar
            .child(printer_group(s, k, layer, fit))
            .child(crate::view::export_group(s, k, layer, true));
    }
    bar.child(printer_group(s, k, layer, fit))
        .child(print_group(s, k, layer, fit))
}
