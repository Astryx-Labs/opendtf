//! The UI (design "B · Pro"): toolbar · tool rail · layers · canvas ·
//! inspector · status bar. Kept in its own file so `rune dev` can hot-patch it
//! live (see rune.toml).

use std::path::{Path, PathBuf};

use rune::tok::type_;
use rune::{
    Color, Cursor, Cx, Drag, El, FileDialogOptions, Icon, MagnifyEvent, Phase, PointerButton,
    ScrollSpec, SurfaceFit, Tx, WheelEvent, col, el, icon, row, text,
};
use rune_kit::{
    Button, ButtonVariant, Dialog, IconButton, Kit, NumberField, Placement, Popover, Progress,
    SegmentedControl, Select, SelectAppearance,
};

use crate::device::Link;
use crate::icons;
use crate::print::{self, Plan};
use crate::view_edit;
use crate::view_kit::{self, SliderRow};
use crate::{
    Gesture, Item, PrintFlow, SECTIONS, State, Tool, WHITE_MODE_HINTS, WHITE_MODES, ZOOM_100,
};
use opendtf_protocol::pass::PrintSpeed;
use opendtf_protocol::weave::{PrintDirection, WeaveStep, WhiteVolume};
use opendtf_rip::color::Intent;
use opendtf_rip::underbase::WhiteMode;

const INKS: [(&str, u32); 5] = [
    ("Black", 0x1a1a1e),
    ("Cyan", 0x00a8e6),
    ("Magenta", 0xe0008c),
    ("Yellow", 0xf9d600),
    ("White", 0xf7f7f7),
];
pub const RULER: f32 = 22.0;

/// A color by hex. Chrome tokens of the dark palette turn into their
/// light-theme values while the light theme is on (see `theme.rs`).
pub fn c(hex: u32) -> Color {
    Color::srgb(crate::theme::map(hex))
}
// Workspace palette (dark RIP chrome).
fn bg_app() -> Color {
    c(0x121419)
}
fn bg_panel() -> Color {
    c(0x17191e)
}
fn bg_canvas() -> Color {
    c(0x0f1115)
}
fn line() -> Color {
    c(0x262a33)
}
pub fn txt() -> Color {
    c(0xe6e8ec)
}
pub fn muted() -> Color {
    c(0x9aa1ad)
}
fn select_col() -> Color {
    c(0x4c8dff)
}
fn violet() -> Color {
    c(0x9b7bff)
}
fn film() -> Color {
    c(0x2a2d34)
}
fn paper() -> Color {
    c(0xeeeef0)
}

pub fn is_image(p: &Path) -> bool {
    opendtf_rip::color::is_supported_image(p)
}

pub fn open_dialog(tx: &mut Tx) {
    let options = FileDialogOptions {
        title: "Add artwork".into(),
        filters: vec![(
            "Artwork, folders and ZIP archives".into(),
            opendtf_rip::color::IMAGE_EXTENSIONS
                .iter()
                .map(|e| e.to_string())
                .chain(["zip".to_string()])
                .collect(),
        )],
        // Folders too: everything inside is added as a batch.
        allow_directories: true,
        ..Default::default()
    };
    tx.open_files(options, |s: &mut State, result, _| match result {
        Ok(Some(files)) => s.add(&files),
        Ok(None) => {}
        Err(e) => s.message = Some(format!("Open dialog failed: {e}")),
    });
}

/// Pick the user's start-up capture (a USB capture of Colorbox starting the
/// printer); the service thread extracts, saves and runs it.
fn capture_dialog(tx: &mut Tx) {
    let options = FileDialogOptions {
        title: "Choose your start-up capture".into(),
        filters: vec![(
            "USB captures".into(),
            ["pcap", "pcapng"].map(String::from).to_vec(),
        )],
        ..Default::default()
    };
    tx.open_files(options, |s: &mut State, result, _| match result {
        Ok(Some(files)) => {
            if let Some(f) = files.into_iter().next() {
                s.request_start(Some(f));
            }
        }
        Ok(None) => {}
        Err(e) => s.message = Some(format!("Open dialog failed: {e}")),
    });
}

/// Dot color and text for the printer status chip.
pub(crate) fn link_chip(s: &State) -> (u32, String) {
    if let Some(ph) = s.print_flow.phase() {
        let color = match ph {
            print::Phase::Paused | print::Phase::PausedCapped | print::Phase::Pausing => 0xe0a030,
            print::Phase::Canceling => 0xe05a5a,
            _ => 0x4c8dff,
        };
        return (color, ph.label().into());
    }
    if let Some(op) = s.print_flow.manual() {
        return (0x4c8dff, op.title().into());
    }
    if let Some((op, _)) = s.print_flow.maintaining() {
        return (0x4c8dff, op.running().into());
    }
    let name = s.printer_name();
    match &s.link {
        Link::Absent => (0x6b7280, "Printer not connected".into()),
        Link::Checking => (0x9aa1ad, format!("{name} · checking…")),
        Link::Ready => (0x4cc38a, format!("{name} ready")),
        Link::Starting { percent } => (0x4c8dff, format!("Starting printer… {percent}%")),
        Link::NeedScript => (0xe0a030, format!("{name} · not started")),
        Link::NeedModel => (0xe0a030, format!("{name} · which printer is it?")),
        Link::Unverified(r) => (0xe0a030, format!("{name} · status {:02X}", r.r400f)),
        Link::NotReady(_) => (0xe0a030, format!("{name} · not started")),
        Link::InUse if cfg!(windows) => (0xe0a030, format!("{name} · uses another driver?")),
        Link::InUse => (0x9aa1ad, format!("{name} · in use elsewhere")),
        Link::Busy => (
            0xd9a441,
            format!("{name} · busy (its own routine), waiting…"),
        ),
        Link::Failed(_) => (0xe05a5a, "Start-up failed".into()),
    }
}

/// Ink cap default: the built-in M1630 profile and a loaded printer profile
/// both limit ink themselves (100 % matched the art in test prints).
pub const PROFILE_DOT_MAX: f32 = 1.0;

pub fn label(t: impl Into<String>) -> El {
    text(t.into()).font(type_::LABEL).color(muted())
}
pub fn value(t: impl Into<String>) -> El {
    text(t.into()).font(type_::LABEL).color(txt())
}
pub fn kv(name: &str, v: impl Into<String>) -> El {
    row().w_full().child(label(name).grow(1.0)).child(value(v))
}
fn vsep() -> El {
    el().size(1.0, 20.0).fill(c(0x2e333d))
}

// ── toolbar ───────────────────────────────────────────────────────────

/// Seconds before a tool rail or toolbar icon shows its name: at once, as in
/// Photoshop; other tooltips keep the runtime's default delay.
pub const QUICK_TIP: f64 = 0.0;

/// A shortcut such as `"C"` or `"⌘K"` as tooltip keycaps (`⌘` reads Ctrl on
/// Windows and Linux).
fn shortcut_caps(key: &str) -> Vec<String> {
    let mut caps = Vec::new();
    let mut rest = key;
    if let Some(r) = key.strip_prefix('⌘') {
        caps.push(
            if cfg!(target_os = "macos") {
                "⌘"
            } else {
                "Ctrl"
            }
            .to_string(),
        );
        rest = r;
    }
    if !rest.is_empty() {
        caps.push(rest.to_string());
    }
    caps
}

/// Height of the top toolbar; also the window's titlebar band on macOS.
pub const TOOLBAR_H: f32 = 52.0;

fn toolbar(s: &State, k: &Kit, inset: f32, layer: &mut Vec<El>) -> El {
    let has = s.has_selection();
    let ib = |ic: &'static Icon, help: &str, enabled: bool| {
        IconButton::new(ic)
            .variant(rune_kit::IconButtonVariant::Ghost)
            .help(help.to_string())
            .disabled(!enabled)
    };
    // Edit actions on the left, printer status and Print on the right. Both
    // sides grow equally from a zero basis, so the transport stays exactly
    // centered whatever the status text says.
    let left = row()
        .key("toolbar-left")
        .grow(1.0)
        .min_w(0.0)
        // Room for the macOS window buttons, inside the left half so the
        // transport is centered on the whole window.
        .pl(inset)
        .gap(4.0)
        .center_y()
        // No logo / app name here: macOS already shows it (menu bar, Dock),
        // like other Mac apps.
        // "Add artwork" lives on the layers list (+), drag and drop, File menu
        // and ⌘O; the toolbar doesn't repeat it.
        .child(
            ib(&icons::DUPLICATE, "Duplicate (⌘D)", has)
                .on_press(|s: &mut State| s.duplicate_selection())
                .build(k)
                .help_delay(QUICK_TIP),
        )
        .child(
            ib(&icons::TRASH, "Delete (⌫)", has)
                .on_press(|s: &mut State| s.remove_selection())
                .build(k)
                .help_delay(QUICK_TIP),
        )
        .child(
            ib(
                &icons::NEST,
                "Auto-nest all onto the least film (Edit → Auto-nest… for options)",
                s.items.len() > 1 && s.gang.running.is_none(),
            )
            .on_press(|s: &mut State| s.auto_nest())
            .build(k)
            .help_delay(QUICK_TIP),
        )
        .child(vsep())
        .child(
            ib(&icons::UNDO, "Undo (⌘Z)", s.can_undo())
                .on_press(|s: &mut State| {
                    s.undo();
                })
                .build(k)
                .help_delay(QUICK_TIP)
                .key("undo"),
        )
        .child(
            ib(&icons::REDO, "Redo (⇧⌘Z)", s.can_redo())
                .on_press(|s: &mut State| {
                    s.redo();
                })
                .build(k)
                .help_delay(QUICK_TIP)
                .key("redo"),
        );
    let right = row()
        .key("toolbar-right")
        .grow(1.0)
        .min_w(0.0)
        .gap(4.0)
        .center_y()
        .justify_end()
        // The printer's state is in the status bar; Start printer is in the
        // Printer menu (and on the start-up error banner). Preflight sits
        // beside Print, where the eye goes before printing.
        .child(control_bar(s, k, layer));
    row()
        .key("toolbar")
        .w_full()
        .h(TOOLBAR_H)
        // Leave room for the macOS window buttons, and let the bar drag the window.
        .px(12.0)
        .window_drag()
        .gap(12.0)
        .center_y()
        .fill(bg_panel())
        .border_sides([0.0, 0.0, 1.0, 0.0], line())
        .child(left)
        .child(right)
}

/// A printer move button: a click makes one step; held past
/// `print::HOLD_DELAY` (when `hold` is set), it keeps moving until released.
/// The caller sets its size and corners.
fn move_button(
    s: &State,
    key: &'static str,
    ic: &'static Icon,
    help: String,
    on: bool,
    hold: Option<print::HoldMove>,
    f: fn(&mut State),
) -> El {
    let pressed = hold.is_some() && hold == s.hold.as_ref().map(|h| h.0);
    let mut b = row()
        .key(key)
        .center()
        .fill(c(if pressed { 0x3a4252 } else { 0x262b35 }))
        .child(rune::icon(ic, 16.0).color(if on || pressed { txt() } else { muted() }))
        .help(help)
        .help_delay(QUICK_TIP);
    if on || pressed {
        b = b
            .role("button")
            .cursor(Cursor::Pointer)
            .hover_fill(c(if pressed { 0x3a4252 } else { 0x303644 }))
            .press_fill(c(0x3a4252))
            .on_press(move |s: &mut State| f(s));
        if let Some(m) = hold {
            // Down at the hold threshold; Up on release, or a canceled Up
            // on Escape, focus loss, the menu closing or a modal opening.
            b = b.long_press_delay(print::HOLD_DELAY).on_long_press_drag(
                move |s: &mut State, d: &mut rune::Drag, _| match d.phase {
                    rune::Phase::Down => s.begin_hold(m),
                    rune::Phase::Up => s.end_hold(),
                    _ => {}
                },
            );
        }
    }
    b
}

/// The toolbar's quick moves beside the printer button (not while printing):
/// film forward, carriage away / toward home, Home & cap. The same checked
/// moves and step sizes as the Printer menu.
fn quick_moves(s: &State) -> Vec<El> {
    let ok = s.manual_ready().is_ok();
    let (jog, feed) = (s.jog_mm(), s.feed_mm());
    let why = match s.manual_ready() {
        Ok(()) => String::new(),
        Err(e) => format!(" ({e})"),
    };
    let seg = |e: El| e.w(32.0).h(30.0);
    let sep = || el().w(1.0).h(18.0).fill(c(0x3a404c));
    vec![
        sep(),
        seg(move_button(
            s,
            "quick-feed",
            &icons::FEED_FWD,
            format!("Feed the film forward {feed:.0} mm. Click for one step, hold to keep feeding. Step size: Printer menu.{why}"),
            ok,
            Some(print::HoldMove::FilmForward),
            |s| s.manual(print::ManualOp::Feed(s.feed_mm())),
        ))
        .label("Feed film forward"),
        sep(),
        seg(move_button(
            s,
            "quick-jog-left",
            &icons::LEFT,
            format!("Carriage {jog:.0} mm away from home. Click for one step, hold to keep moving.{why}"),
            ok,
            Some(print::HoldMove::CarriageAway),
            |s| s.manual(print::ManualOp::Jog(s.jog_mm())),
        ))
        .w(30.0)
        .label("Carriage away from home"),
        seg(move_button(
            s,
            "quick-jog-right",
            &icons::RIGHT,
            format!("Carriage {jog:.0} mm toward home. Click for one step, hold to keep moving.{why}"),
            ok,
            Some(print::HoldMove::CarriageHome),
            |s| s.manual(print::ManualOp::Jog(-s.jog_mm())),
        ))
        .w(30.0)
        .label("Carriage toward home"),
        sep(),
        seg(move_button(
            s,
            "quick-home-cap",
            &icons::HOME_CAP,
            format!("Home & cap: park the carriage and cap the head{why}"),
            ok,
            None,
            |s| s.manual(print::ManualOp::HomeAndCap),
        ))
        .label("Home and cap"),
    ]
}

/// The printer menu under the control bar's printer button (C1 design):
/// the state, film and carriage moves with their step sizes, then the
/// printer actions as a plain list. Explanations live in tooltips.
fn jog_menu(s: &State, k: &Kit, trigger: El, layer: &mut Vec<El>) -> El {
    use opendtf_usb::jog::{FEED_STEPS_MM, JOG_STEPS_MM};
    let ready = s.manual_ready();
    let ok = ready.is_ok();
    let idle = matches!(s.print_flow, PrintFlow::Idle);
    let names = |v: &[f64; 3]| -> Vec<String> { v.iter().map(|m| format!("{m:.0}")).collect() };
    let jog_names = names(&JOG_STEPS_MM);
    let feed_names = names(&FEED_STEPS_MM);
    let jn: Vec<&str> = jog_names.iter().map(String::as_str).collect();
    let fn_: Vec<&str> = feed_names.iter().map(String::as_str).collect();
    let (jog, feed) = (s.jog_mm(), s.feed_mm());
    const CHECKED: &str = "Moves are checked: the cap tray goes down first, the carriage stays \
        inside the calibrated travel, and every move is verified.";
    // A square arrow button: a click makes one step; held past
    // `print::HOLD_DELAY` (when `hold` is set), it keeps moving until released.
    let arrow = |key: &'static str,
                 ic: &'static Icon,
                 help: String,
                 on: bool,
                 hold: Option<print::HoldMove>,
                 f: fn(&mut State)| {
        move_button(s, key, ic, help, on, hold, f)
            .size(30.0, 28.0)
            .radius(6.0)
    };
    let steps = |key: &'static str, names: &[&str], cur: usize, f: fn(&mut State, usize)| {
        SegmentedControl::new(names, Some(cur))
            .on_pick(move |s: &mut State, i, _| f(s, i))
            .segment_size(34.0, 24.0)
            .fit()
            .build(k)
            .key(key)
    };
    let move_row = |name: &str, a: El, b: El, step: El| {
        row()
            .w_full()
            .gap(6.0)
            .center_y()
            .child(label(name.to_string()).w(64.0))
            .child(a)
            .child(b)
            .child(el().grow(1.0))
            .child(step)
            .child(label("mm"))
    };
    let film = move_row(
        "Film",
        arrow(
            "feed-back",
            &icons::FEED_BACK,
            "Reverse film feed isn't supported (forward only)".into(),
            false,
            None,
            |_| {},
        ),
        arrow(
            "feed-fwd",
            &icons::FEED_FWD,
            format!(
                "Feed the film forward {feed:.0} mm. Click for one step, hold to keep feeding. {CHECKED}"
            ),
            ok,
            Some(print::HoldMove::FilmForward),
            |s| {
                s.jog_open = false;
                s.manual(print::ManualOp::Feed(s.feed_mm()))
            },
        ),
        steps("feed-step", &fn_, s.feed_step, |s, i| s.feed_step = i),
    );
    let carriage = move_row(
        "Carriage",
        // As the printer's panel: ◀ moves away from home, ▶ toward home.
        arrow(
            "jog-left",
            &icons::LEFT,
            format!(
                "Carriage {jog:.0} mm away from home. Click for one step, hold to keep moving. {CHECKED}"
            ),
            ok,
            Some(print::HoldMove::CarriageAway),
            |s| s.manual(print::ManualOp::Jog(s.jog_mm())),
        ),
        arrow(
            "jog-right",
            &icons::RIGHT,
            format!(
                "Carriage {jog:.0} mm toward home. Click for one step, hold to keep moving. {CHECKED}"
            ),
            ok,
            Some(print::HoldMove::CarriageHome),
            |s| s.manual(print::ManualOp::Jog(-s.jog_mm())),
        ),
        steps("jog-step", &jn, s.jog_step, |s, i| s.jog_step = i),
    );
    // The printer actions, as a menu. Blocked by the Lancelot driver, a
    // disabled action says how to fix it.
    let blocked = s.driver_blocked();
    let item = |key: &'static str,
                title: &'static str,
                time: &'static str,
                help: &str,
                on: bool,
                f: fn(&mut State)| {
        let mut r = row()
            .key(key)
            .w_full()
            .h(30.0)
            .px(8.0)
            .radius(6.0)
            .center_y()
            .child(
                text(title)
                    .font(type_::BODY)
                    .color(if on { txt() } else { muted() }),
            )
            .child(el().grow(1.0))
            .child(label(time))
            .help(match blocked {
                Some(b) if !on => b.to_string(),
                _ => help.to_string(),
            });
        if on {
            r = r
                .role("menuitem")
                .label(title)
                .cursor(Cursor::Pointer)
                .hover_fill(c(0x262b35))
                .on_press(move |s: &mut State| {
                    s.jog_open = false;
                    f(s)
                });
        }
        r
    };
    let busy = idle && ok;
    let name = s.printer_name();
    let state = match &ready {
        Ok(()) => "Ready".to_string(),
        Err(_) => link_chip(s).1,
    };
    let mut body = col().w_full().gap(10.0).padding(12.0).child(
        row()
            .w_full()
            .center_y()
            .child(value(name).grow(1.0))
            .child(label(state)),
    );
    if let Err(e) = ready {
        body = body.child(
            text(e)
                .font(type_::LABEL)
                .color(c(0xe5b94e))
                .w_full()
                .wrap(),
        );
    }
    // Windows: the printer is on USB but OpenDTF can't open it, usually
    // because it still uses the Lancelot driver.
    if cfg!(windows) && s.link == Link::InUse && crate::driver::scripts_dir().is_some() {
        body = body.child(item(
            "menu-driver",
            "Switch to OpenDTF driver…",
            "",
            "Switch the printer's USB driver from the Lancelot driver to OpenDTF's (Windows asks \
             for permission). Colorbox can't print until you switch back in Settings › Printers › M1630.",
            crate::driver::can_switch(),
            |s| s.switch_driver(crate::driver::Target::OpenDtf),
        ));
    }
    // While printing: clean the head at the next safe point.
    if let Some(phase) = s.print_flow.phase()
        && matches!(s.print_flow, PrintFlow::Printing { .. })
        && matches!(phase, print::Phase::Running | print::Phase::Pausing)
    {
        let asked = s.clean_during_print_requested();
        body = body.child(item(
            "menu-clean-now",
            if asked {
                "Head cleaning requested"
            } else {
                "Clean at the next safe point"
            },
            "≈ 45 s",
            "After the current pass, with the carriage at home: park, cap, clean the head, then \
             go on with the next pass. The film doesn't move, so the print stays in register.",
            !asked,
            |s| s.request_clean_during_print(),
        ));
    }
    body = body
        .child(film)
        .child(carriage)
        .child(el().w_full().h(1.0).fill(line()))
        .child(
            col()
                .w_full()
                .gap(0.0)
                .child(item(
                    "home-cap",
                    "Home & cap",
                    "",
                    "Park the carriage and cap the head (do this after moving the carriage)",
                    ok,
                    |s| s.manual(print::ManualOp::HomeAndCap),
                ))
                .child(item(
                    "menu-full-maint",
                    "Full maintenance",
                    "≈ 2 min",
                    "Two head cleanings, a nozzle check, then the film 50 mm forward; ends capped",
                    busy && s.sched == crate::schedule::Phase::Idle,
                    |s| s.request_full_maint(),
                ))
                .child(item(
                    "menu-nozzle",
                    "Nozzle check",
                    "≈ 20 s",
                    "Prints all 180 nozzles of every ink row",
                    busy,
                    |s| s.request_nozzle_check(),
                ))
                .child(item(
                    "menu-clean",
                    print::MaintOp::Clean.title(),
                    print::MaintOp::Clean.duration(),
                    print::MaintOp::Clean.summary(),
                    busy,
                    |s| s.request_maint(print::MaintOp::Clean),
                ))
                .child(item(
                    "menu-power-flush",
                    print::MaintOp::PowerFlush.title(),
                    print::MaintOp::PowerFlush.duration(),
                    print::MaintOp::PowerFlush.summary(),
                    busy,
                    |s| s.request_maint(print::MaintOp::PowerFlush),
                ))
                .child(item(
                    "menu-load-ink",
                    print::MaintOp::LoadInk.title(),
                    print::MaintOp::LoadInk.duration(),
                    print::MaintOp::LoadInk.summary(),
                    busy,
                    |s| s.request_maint(print::MaintOp::LoadInk),
                ))
                .child(item(
                    "menu-cut",
                    print::MaintOp::Cut.title(),
                    print::MaintOp::Cut.duration(),
                    print::MaintOp::Cut.summary(),
                    busy,
                    |s| s.request_maint(print::MaintOp::Cut),
                )),
        );
    Popover::new("jog-menu")
        .trigger(trigger)
        .placement(Placement::BottomStart)
        .width(330.0)
        .child(body)
        .open(s.jog_open)
        .on_close(|s: &mut State| s.jog_open = false)
        .build(k, layer)
}

/// "Cancel printing?": the job keeps running until confirmed.
fn cancel_dialog(s: &State, k: &Kit, layer: &mut Vec<El>) {
    if !s.cancel_confirm || s.print_flow.printing().is_none() {
        return;
    }
    let p = s.print_flow.printing().cloned().unwrap_or_default();
    let body = col()
        .w_full()
        .gap(8.0)
        .child(value(format!("{} of {} passes printed.", p.done, p.total)))
        .child(
            text(
                "The pass being printed finishes, then: pump off, head off, carriage home, \
                 head capped. The sheet can't be resumed afterwards.",
            )
            .font(type_::BODY)
            .color(txt())
            .w_full()
            .wrap(),
        );
    let actions = row()
        .w_full()
        .px(16.0)
        .py(12.0)
        .gap(8.0)
        .justify_end()
        .child(
            Button::new("Keep printing")
                .variant(ButtonVariant::Ghost)
                .on_press(|s: &mut State| s.dismiss_cancel_print())
                .build(k)
                .key("cancel-keep"),
        )
        .child(
            Button::new("Cancel printing")
                .variant(ButtonVariant::Danger)
                .on_press(|s: &mut State| s.confirm_cancel_print())
                .build(k)
                .key("cancel-go"),
        );
    Dialog::new("cancel-confirm", "Cancel printing?")
        .width(460.0)
        .fit()
        .body_padded(true)
        .open(true)
        .on_close(|s: &mut State| s.dismiss_cancel_print())
        .child(body)
        .footer(actions)
        .build(k, layer);
}

/// Plan rows for the confirmation dialog.
fn plan_rows(s: &State, p: &Plan) -> El {
    let (cleans, first_clean) = if p.nozzle_check {
        (0, None)
    } else {
        print::cleans_during(
            p.passes,
            s.prefs.prefs.passes_since_clean,
            s.prefs.prefs.clean_every_passes,
        )
    };
    let est = p.est_secs + cleans as f64 * print::CLEAN_DURING_PRINT_SECS;
    let mins = (est / 60.0).floor();
    let secs = est - mins * 60.0;
    let mut col_el = col()
        .w_full()
        .gap(8.0)
        .child(kv(
            if p.nozzle_check {
                "Pattern"
            } else {
                "Orientation"
            },
            if p.align.is_some() {
                "21 blocks, both ways, black only"
            } else if p.nozzle_check {
                "All 180 nozzles × 6 ink rows"
            } else if s.print.mirror {
                "Mirrored for transfer"
            } else {
                "Not mirrored (reads as on screen)"
            },
        ))
        .child(kv(
            "Passes",
            if p.align.is_some() {
                format!("2 · out and back at {}, one band of film", p.speed.label())
            } else if p.nozzle_check {
                "1 · single pass, large drops".to_string()
            } else {
                format!("{} · 8-pass weave, 720 × 1440", p.passes)
            },
        ))
        .children((!p.nozzle_check).then(|| {
            kv(
                "White",
                match p.white_volume {
                    WhiteVolume::Normal => "normal",
                    WhiteVolume::Double => "double (≈ 2.5× passes)",
                },
            )
        }))
        .children((!p.nozzle_check).then(|| {
            kv(
                "Resolution",
                format!(
                    "{} dpi · {} passes{}",
                    p.mode.label(),
                    p.mode.passes,
                    match (p.mode.drops, s.print.large_drops) {
                        (3, _) => " · 3 drops",
                        (_, true) => " · 2 drops",
                        _ => " · small drops only",
                    }
                ),
            )
        }))
        .children((!p.nozzle_check).then(|| {
            kv(
                "Feather",
                format!(
                    "{} · {}-row step",
                    if p.weave().effective_step() == WeaveStep::Fine {
                        "Fine"
                    } else {
                        "Standard"
                    },
                    p.step_rows()
                ),
            )
        }))
        .children((!p.nozzle_check).then(|| kv("Direction", p.direction.label())))
        .children((!p.nozzle_check).then(|| kv("Speed", speed_text(s.printer_model(), p.speed))))
        .children(
            (!p.nozzle_check
                && p.home_adjust != 0
                && p.direction == opendtf_protocol::weave::PrintDirection::Bidirectional)
                .then(|| kv("Two-way alignment", format!("{:+}", p.home_adjust))),
        )
        .children((!p.nozzle_check && cleans > 0).then(|| {
            kv(
                "Head cleaning",
                match (cleans, first_clean) {
                    (1, Some(k)) => format!("During this print (after ≈ pass {k}, ≈ 45 s)"),
                    (n, Some(k)) => format!(
                        "{n} during this print (the first after ≈ pass {k}, every {} passes, ≈ 45 s each)",
                        s.prefs.prefs.clean_every_passes
                    ),
                    _ => String::new(),
                },
            )
        }))
        .children(p.auto_cut.then(|| {
            kv(
                "Automatic cutter",
                "On · after printing: feed 100 mm, cut, pull back 60 mm",
            )
        }))
        .child(kv(
            "Estimated time",
            format!(
                "≈ {mins:.0} min {secs:02.0} s ({:.2} s per pass{})",
                print::secs_per_pass_at(p.direction, p.speed),
                if p.auto_cut { ", cut ≈ 25 s" } else { "" }
            ),
        ))
        .child(kv(
            "Film used",
            format!("{:.0} mm (artwork {:.0} mm long)", p.film_mm, p.print_mm),
        ))
        .child(kv(
            "Ink width from home end",
            format!("{:.0} mm", p.ink_width_mm),
        ))
        .child(kv(
            "Largest carriage target",
            format!("{} counts (limit {})", p.max_target, p.max_travel),
        ))
        .child(kv(
            "Print buffers",
            format!("{:.0} MB", p.buffer_bytes as f64 / 1e6),
        ))
        .children((!p.nozzle_check).then(|| crate::view_project::plan_cost_rows(s, p)));
    for w in &p.warnings {
        col_el = col_el.child(notice(w, c(0xe5b94e)));
    }
    if let Some(b) = &p.blocker {
        col_el = col_el.child(notice(b, c(0xf06b6b)));
    }
    col_el
}

fn notice(t: &str, color: Color) -> El {
    row()
        .w_full()
        .gap(8.0)
        .padding(10.0)
        .radius(8.0)
        .fill(c(0x1d2027))
        .border(1.0, color)
        .child(
            text(t.to_string())
                .font(type_::LABEL)
                .color(txt())
                .grow(1.0)
                .shrink()
                .wrap(),
        )
}

/// The print dialog's Printer row is shown once a system printer is added
/// (M1630-only users see the dialog as before).
pub fn printer_row_shown(s: &State) -> bool {
    !s.sys_printers().is_empty()
}

/// The Printer row's entries: the M1630 (not with the printer tools off),
/// then each added printer, with their states.
pub fn printer_choices(s: &State) -> Vec<String> {
    let mut names = Vec::new();
    if s.printer_tools() {
        let (_, m1630_state) = link_chip(s);
        names.push(format!("{} · {}", s.printer_name(), m1630_state));
    }
    for p in s.sys_printers() {
        names.push(format!(
            "{} · {}",
            p.display_name(),
            s.sys_state(&p.name).label()
        ));
    }
    names
}

/// The print dialog's Printer row: the M1630 and each added printer, with
/// its state. Its list goes into `pops` (drawn above the dialog).
fn printer_row(s: &State, k: &Kit, pops: &mut Vec<El>) -> Option<El> {
    if !printer_row_shown(s) {
        return None;
    }
    let names = printer_choices(s);
    // With the printer tools off the M1630 isn't listed: the first entry
    // is the first system printer.
    let skip = usize::from(!s.printer_tools());
    let cur = match &s.sys.dialog {
        Some(d) => s
            .sys_printers()
            .iter()
            .position(|p| p.name == d.printer)
            .map_or(0, |i| i + 1),
        None => 0,
    };
    let current = names[cur.saturating_sub(skip).min(names.len() - 1)].clone();
    let choices = names.clone();
    let sel = Select::new("print-printer", &names)
        .label("Printer")
        .appearance(SelectAppearance::Field)
        .width(340.0)
        .current(Some(current.as_str()))
        .open(s.sys.select == Some("print-printer"))
        .on_toggle(|s: &mut State| {
            s.sys.select = if s.sys.select == Some("print-printer") {
                None
            } else {
                Some("print-printer")
            }
        })
        .on_close(|s: &mut State| s.sys.select = None)
        .on_choose(move |s: &mut State, v: &str, _| {
            if let Some(i) = choices.iter().position(|n| n == v) {
                s.choose_sheet_printer(i + skip);
            }
        })
        .build(k, pops);
    Some(
        row()
            .key("print-printer-row")
            .w_full()
            .gap(12.0)
            .center_y()
            .child(label("Printer").grow(1.0))
            .child(sel),
    )
}

/// Page indices (print order, row by row) placed as the pages join on the
/// table: row by row, and right to left when the pages are mirrored.
pub fn sys_page_layout(n: usize, cols: usize, mirror: bool) -> Vec<usize> {
    let cols = cols.max(1);
    let mut out = Vec::with_capacity(n);
    for start in (0..n).step_by(cols) {
        let row: Vec<usize> = (start..(start + cols).min(n)).collect();
        if mirror {
            out.extend(row.into_iter().rev());
        } else {
            out.extend(row);
        }
    }
    out
}

/// The print dialog with a system printer chosen: paper, page previews,
/// the summary, a blocker if there is one, Cancel / Print.
fn sys_print_dialog(s: &State, k: &Kit, layer: &mut Vec<El>) {
    use opendtf_protocol::paper::Paper;
    let Some(d) = &s.sys.dialog else {
        return;
    };
    let mut pops = Vec::new();
    let row_ = printer_row(s, k, &mut pops);
    let names: Vec<String> = Paper::PRESETS.iter().map(|p| p.label()).collect();
    let mut paper_names = names.clone();
    if !Paper::PRESETS.contains(&d.paper) {
        paper_names.push(d.paper.label());
    }
    let cur = d.paper.label();
    let paper = Select::new("print-paper", &paper_names)
        .label("Paper")
        .appearance(SelectAppearance::Field)
        .width(340.0)
        .current(Some(cur.as_str()))
        .open(s.sys.select == Some("print-paper"))
        .on_toggle(|s: &mut State| {
            s.sys.select = if s.sys.select == Some("print-paper") {
                None
            } else {
                Some("print-paper")
            }
        })
        .on_close(|s: &mut State| s.sys.select = None)
        .on_choose(|s: &mut State, v: &str, _| {
            if let Some(p) = Paper::PRESETS.iter().find(|p| p.label() == v) {
                s.set_sys_paper(*p);
            } else {
                s.sys.select = None;
            }
        })
        .build(k, &mut pops);
    let paper_row = row()
        .key("print-paper-row")
        .w_full()
        .gap(12.0)
        .center_y()
        .child(label("Paper").grow(1.0))
        .child(paper);
    let planned = s.sys_planned();
    let (pages, blocker) = match planned.map(|p| &p.result) {
        Some(Ok(pg)) => (Some(pg), None),
        Some(Err(e)) => (None, Some(e.clone())),
        None => (None, None),
    };
    let previews = match pages {
        Some(pg) => {
            // Laid out as the pages join on the table: mirrored, the
            // pieces swap sides, so the columns run right to left.
            let cols = pg.cols.max(1);
            let order = sys_page_layout(pg.thumbs.len(), cols, pg.mirror);
            let small = pg.thumbs.len() > 1;
            let (tw, th) = if pg.thumbs.len() > 4 {
                (64.0, 83.0)
            } else {
                (96.0, 124.0)
            };
            let mut grid = col().gap(6.0);
            for line in order.chunks(cols).take(3) {
                grid = grid.child(row().gap(6.0).children(line.iter().map(|&i| {
                    let mut cell = el()
                        .size(tw, th)
                        .role("img")
                        .label(format!("Page {}", i + 1))
                        .child(
                            el().w_full()
                                .h_full()
                                .pixels_fit(&pg.thumbs[i], SurfaceFit::Fit),
                        );
                    if small {
                        cell = cell.child(
                            el().absolute(4.0, 4.0)
                                .px(5.0)
                                .py(1.0)
                                .radius(4.0)
                                .fill(c(0x23272f))
                                .child(
                                    text(format!("{}", i + 1))
                                        .font(view_kit::CAPTION)
                                        .color(txt()),
                                ),
                        );
                    }
                    cell
                })));
            }
            row()
                .key("print-pages")
                .w_full()
                .padding(12.0)
                .radius(8.0)
                .fill(c(0x121419))
                .border(1.0, view_kit::line())
                .center()
                .child(grid)
        }
        None if blocker.is_none() => col()
            .w_full()
            .gap(10.0)
            .child(label("Laying out the pages…"))
            .child(Progress::new(None).build(k)),
        None => el(),
    };
    let summary = pages.map(|pg| {
        col()
            .w_full()
            .gap(4.0)
            .child(
                text(format!(
                    "{} {} · 100%{}",
                    pg.count,
                    if pg.count == 1 { "page" } else { "pages" },
                    if pg.mirror { " · mirrored" } else { "" }
                ))
                .font(type_::LABEL)
                .color(txt()),
            )
            .children((pg.count > 1).then(|| {
                text("Trim the margin on the edges that join, then butt the pages together.")
                    .key("print-split-note")
                    .font(view_kit::CAPTION)
                    .color(muted())
            }))
            .children(s.sheet_wants_white().then(|| {
                text("No white ink on this printer")
                    .key("print-no-white")
                    .font(view_kit::CAPTION)
                    .color(muted())
            }))
    });
    let driver_color = s.sys_driver_adjusts_color(&d.printer).then(|| {
        text("The driver also adjusts color. Turn Color adjustment off in Details… for accurate color.")
            .key("print-driver-color")
            .font(view_kit::CAPTION)
            .color(c(0xe5b94e))
            .w_full()
            .wrap()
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
    let can = pages.is_some() && !s.sys.sending;
    let actions = row()
        .w_full()
        .px(16.0)
        .py(12.0)
        .gap(8.0)
        .justify_end()
        .child(
            Button::new("Cancel")
                .variant(ButtonVariant::Ghost)
                .on_press(|s: &mut State| s.close_sys_print())
                .build(k)
                .key("print-cancel"),
        )
        .child(
            Button::new("Print")
                .variant(ButtonVariant::Contrast)
                .disabled(!can)
                .on_press(|s: &mut State| s.confirm_sys_print())
                .build(k)
                .key("print-go"),
        );
    Dialog::new("print-confirm", "Print this sheet?")
        .description("Prints at 100% through the printer's own driver.")
        .width(520.0)
        .fit()
        .body_padded(true)
        .open(true)
        .on_close(|s: &mut State| s.close_sys_print())
        .child(
            col()
                .w_full()
                .gap(14.0)
                .children(row_)
                .child(paper_row)
                .child(previews)
                .children(summary)
                .children(driver_color)
                .children(red),
        )
        .footer(actions)
        .build(k, layer);
    layer.extend(pops);
}

/// "Print sheet" confirmation: the plan, the safety question, Print / Cancel.
fn print_dialog(s: &State, k: &Kit, layer: &mut Vec<El>) {
    if s.sys.dialog.is_some() {
        sys_print_dialog(s, k, layer);
        return;
    }
    if !s.print_flow.dialog_open() {
        return;
    }
    let mut pops = Vec::new();
    let printer = printer_row(s, k, &mut pops);
    let (body, can_print) = match &s.print_flow {
        PrintFlow::Confirm(prep) => (plan_rows(s, &prep.plan), prep.plan.printable()),
        PrintFlow::Refused(e) => (notice(e, c(0xf06b6b)), false),
        _ => (
            col()
                .w_full()
                .gap(10.0)
                .child(label("Composing and weaving the sheet…"))
                .child(Progress::new(None).build(k)),
            false,
        ),
    };
    // Preflight issues first (not for a nozzle check), with their fixes.
    let nozzle_job = matches!(&s.print_flow, PrintFlow::Confirm(p) if p.plan.nozzle_check);
    let issues = if nozzle_job {
        0
    } else {
        s.preflight_checks().iter().filter(|c| !c.0).count()
    };
    let checks = (can_print && issues > 0).then(|| {
        col()
            .key("print-preflight")
            .w_full()
            .gap(8.0)
            .padding(12.0)
            .radius(8.0)
            .fill(c(0x2a2416))
            .border(1.0, c(0x5c4a1f))
            .child(
                text(format!(
                    "Preflight found {issues} {}",
                    if issues == 1 { "issue" } else { "issues" }
                ))
                .font(type_::LABEL)
                .color(c(0xe5b94e)),
            )
            .child(preflight_rows(s, k, true))
    });
    let ask = can_print.then(|| {
        text("The printer will move. Film loaded and you're at the printer?")
            .font(type_::BODY)
            .color(txt())
            .w_full()
            .wrap()
    });
    let actions = row()
        .w_full()
        .px(16.0)
        .py(12.0)
        .gap(8.0)
        .justify_end()
        .child(
            Button::new("Cancel")
                .variant(ButtonVariant::Ghost)
                .on_press(|s: &mut State| s.cancel_print())
                .build(k)
                .key("print-cancel"),
        )
        .child(
            Button::new(if issues > 0 { "Print anyway" } else { "Print" })
                .variant(ButtonVariant::Contrast)
                .disabled(!can_print)
                .on_press(|s: &mut State| s.confirm_print())
                .build(k)
                .key("print-go"),
        );
    let nozzle = matches!(&s.print_flow, PrintFlow::Confirm(p) if p.plan.nozzle_check);
    let align = match &s.print_flow {
        PrintFlow::Confirm(p) => p.plan.align,
        _ => None,
    };
    let align_title;
    let title = if let Some(sp) = align {
        align_title = format!("Print the {} alignment test?", sp.label());
        align_title.as_str()
    } else if nozzle {
        "Print a nozzle check?"
    } else {
        "Print this sheet?"
    };
    Dialog::new("print-confirm", title)
        .description("The app starts the printer up when it connects; wait for Ready.")
        .width(520.0)
        .fit()
        .body_padded(true)
        .open(true)
        .on_close(|s: &mut State| s.cancel_print())
        .child(
            col()
                .w_full()
                .gap(14.0)
                .children(printer)
                .children(checks)
                .child(body)
                .children(ask),
        )
        .footer(actions)
        .build(k, layer);
    layer.extend(pops);
}

/// A print error, verbatim, until dismissed.
fn banner(s: &State, k: &Kit) -> Option<El> {
    let msg = s.banner.as_ref()?;
    Some(
        row()
            .key("banner")
            .w_full()
            .gap(12.0)
            .px(14.0)
            .py(10.0)
            .center_y()
            .fill(c(0x3a1d22))
            .border_sides([0.0, 0.0, 1.0, 0.0], c(0x7a2e37))
            .child(
                text(s.banner_title.clone())
                    .font(type_::TITLE)
                    .color(c(0xffb4b4)),
            )
            .child(
                text(msg.clone())
                    .role("alert")
                    .font(type_::LABEL)
                    .color(txt())
                    .grow(1.0)
                    .shrink()
                    .wrap(),
            )
            .children(driver_switch_button(
                k,
                msg == crate::print::DRIVER_CONFLICT,
            ))
            .child(
                Button::new("Dismiss")
                    .variant(ButtonVariant::Ghost)
                    .on_press(|s: &mut State| s.banner = None)
                    .build(k),
            ),
    )
}

/// "Switch to OpenDTF driver…" in a banner about the Lancelot driver
/// (Windows, with the driver scripts installed).
fn driver_switch_button(k: &Kit, conflict: bool) -> Option<El> {
    (conflict && crate::windows() && crate::driver::scripts_dir().is_some()).then(|| {
        Button::new("Switch to OpenDTF driver…")
            .variant(ButtonVariant::Contrast)
            .disabled(!crate::driver::can_switch())
            .help(
                "Switch the printer's USB driver from the Lancelot driver to OpenDTF's (Windows \
                 asks for permission). Colorbox can't print until you switch back in Settings."
                    .to_string(),
            )
            .on_press(|s: &mut State| {
                s.banner = None;
                s.switch_driver(crate::driver::Target::OpenDtf)
            })
            .build(k)
            .key("banner-switch-driver")
    })
}

/// A scheduled run was skipped for the waste bottle.
fn waste_paused_banner(s: &State, k: &Kit) -> Option<El> {
    let pct = s.waste_paused.filter(|_| s.printer_tools())?;
    Some(
        row()
            .key("waste-paused-banner")
            .w_full()
            .gap(12.0)
            .px(14.0)
            .py(10.0)
            .center_y()
            .fill(c(0x2a2618))
            .border_sides([0.0, 0.0, 1.0, 0.0], c(0x5a4e2a))
            .child(
                text("Maintenance paused")
                    .font(type_::TITLE)
                    .color(c(0xd8c48e)),
            )
            .child(
                text(format!(
                    "Scheduled maintenance paused: the waste bottle is about {pct:.0} % full. \
                     Empty it, then choose I emptied the waste bottle…"
                ))
                .role("alert")
                .font(type_::LABEL)
                .color(txt())
                .grow(1.0)
                .shrink()
                .wrap(),
            )
            .child(
                Button::new("I emptied the waste bottle…")
                    .variant(ButtonVariant::Contrast)
                    .on_press(|s: &mut State| s.waste_ask())
                    .build(k)
                    .key("waste-paused-emptied"),
            )
            .child(
                Button::new("Settings…")
                    .variant(ButtonVariant::Ghost)
                    .on_press(|s: &mut State| {
                        s.open_prefs();
                        s.prefs_open_page(crate::prefs::Page::Maintenance);
                    })
                    .build(k)
                    .key("waste-paused-settings"),
            )
            .child(
                IconButton::new(&icons::CLOSE)
                    .variant(rune_kit::IconButtonVariant::Ghost)
                    .help("Dismiss (scheduled runs stay paused until it's emptied)".to_string())
                    .size_px(24.0, 24.0)
                    .on_press(|s: &mut State| s.waste_paused = None)
                    .build(k)
                    .key("waste-paused-dismiss"),
            ),
    )
}

/// Run now on a schedule paused for the waste bottle: the same warning as
/// a head cleaning, once.
fn waste_run_dialog(s: &State, k: &Kit, layer: &mut Vec<El>) {
    let Some(idx) = s.waste_run_confirm else {
        return;
    };
    let body = col().w_full().gap(10.0).child(notice(
        &format!(
            "The waste bottle is {} full. This run's cleanings add more waste ink. Run anyway?",
            s.waste_pct_words()
        ),
        c(0xe5b94e),
    ));
    let actions = row()
        .w_full()
        .px(16.0)
        .py(12.0)
        .gap(8.0)
        .justify_end()
        .child(
            Button::new("Cancel")
                .variant(ButtonVariant::Ghost)
                .on_press(|s: &mut State| s.waste_run_confirm = None)
                .build(k)
                .key("waste-run-cancel"),
        )
        .child(
            Button::new("Run anyway")
                .variant(ButtonVariant::Contrast)
                .on_press(move |s: &mut State| s.run_schedule_now_confirmed(idx))
                .build(k)
                .key("waste-run-go"),
        );
    Dialog::new("waste-run-confirm", "Run maintenance now?")
        .width(520.0)
        .fit()
        .body_padded(true)
        .open(true)
        .on_close(|s: &mut State| s.waste_run_confirm = None)
        .child(body)
        .footer(actions)
        .build(k, layer);
}

/// Start-up needs the user's capture once, or the start-up failed.
fn startup_banner(s: &State, k: &Kit) -> Option<El> {
    if !s.printer_tools() {
        return None;
    }
    let (title, msg, fill, edge, ink) = match &s.link {
        Link::NeedScript => (
            "Start-up",
            "Choose your start-up capture once (a USB capture of the vendor software starting the printer)."
                .to_string(),
            0x1d2a3a,
            0x2e4a7a,
            0xb4d0ff,
        ),
        Link::Failed(e) if crate::print::driver_conflict(e) => (
            "Start-up failed",
            crate::print::DRIVER_CONFLICT.to_string(),
            0x3a1d22,
            0x7a2e37,
            0xffb4b4,
        ),
        Link::Failed(e) => (
            "Start-up failed",
            format!("{e}\nCheck the printer, then press Start printer to try again."),
            0x3a1d22,
            0x7a2e37,
            0xffb4b4,
        ),
        Link::NotReady(r) => (
            "Not started",
            format!(
                "The printer didn't report that it finished its own start-up within 2 minutes ({r}). When it is idle, press Start printer."
            ),
            0x2a2618,
            0x5a4e2a,
            0xd8c48e,
        ),
        _ => return None,
    };
    let need = s.link == Link::NeedScript;
    let conflict = matches!(&s.link, Link::Failed(e) if crate::print::driver_conflict(e));
    let switch = driver_switch_button(k, conflict);
    Some(
        row()
            .key("startup-banner")
            .w_full()
            .gap(12.0)
            .px(14.0)
            .py(10.0)
            .center_y()
            .fill(c(fill))
            .border_sides([0.0, 0.0, 1.0, 0.0], c(edge))
            .child(text(title).font(type_::TITLE).color(c(ink)))
            .child(
                text(msg)
                    .role("alert")
                    .font(type_::LABEL)
                    .color(txt())
                    .grow(1.0)
                    .shrink()
                    .wrap(),
            )
            .child(if let Some(b) = switch {
                b
            } else if need {
                Button::new("Choose capture…")
                    .variant(ButtonVariant::Contrast)
                    .help("Pick a .pcap/.pcapng of the vendor software starting the printer; it's read once and kept in your app-support folder".to_string())
                    .on_press(|_: &mut State, tx: &mut Tx| capture_dialog(tx))
                    .build(k)
            } else {
                Button::new("Start printer")
                    .variant(ButtonVariant::Ghost)
                    .on_press(|s: &mut State| s.request_start(None))
                    .build(k)
            }),
    )
}

// ── tool rail ─────────────────────────────────────────────────────────

fn tool_rail(s: &State, k: &Kit) -> El {
    let mut rail = col()
        .key("tools")
        .w(52.0)
        .h_full()
        .gap(4.0)
        .py(10.0)
        .items_center()
        .fill(bg_panel())
        .border_sides([0.0, 1.0, 0.0, 0.0], line());
    for (i, t) in Tool::ALL.iter().enumerate() {
        if i == 3 {
            rail = rail.child(el().size(26.0, 1.0).fill(c(0x2e333d)).my(4.0));
        }
        let ic: &'static Icon = icons::tool_icon(*t);
        let t = *t;
        let active = s.shown_tool() == t;
        rail = rail.child(
            IconButton::new(ic)
                .variant(rune_kit::IconButtonVariant::Ghost)
                .help(t.name().to_string())
                .pressed(active)
                .size_px(40.0, 40.0)
                .on_press(move |s: &mut State| s.set_tool(t))
                .build(k)
                .help_keys(shortcut_caps(t.key()))
                .help_side(rune::Side::Right)
                .help_delay(QUICK_TIP),
        );
    }
    // Printer actions (nozzle check, cleaning, load ink, cut) live in the
    // control bar's printer menu.
    rail
}

/// Confirmation for head cleaning / load ink: what happens, how long, the
/// safety question, Start / Cancel.
/// "Run full maintenance?": two cleanings, a nozzle check and 50 mm of film.
/// "Start the day with Full maintenance?" (`daily.rs`).
fn daily_dialog(s: &State, k: &Kit, layer: &mut Vec<El>) {
    if !s.daily_open {
        return;
    }
    let name = s.printer_name();
    let overfill = s.waste_overfills(crate::schedule::run_pump_s(&crate::schedule::FULL_STEPS));
    let body = col()
        .w_full()
        .gap(12.0)
        .children(overfill.then(|| {
            notice(
                &format!(
                    "The waste bottle is {} full. Two head cleanings add more waste ink. Run \
                     anyway?",
                    s.waste_pct_words()
                ),
                c(0xe5b94e),
            )
            .key("daily-waste-warning")
        }))
        .child(
            text(format!(
                "The {name} is ready, and there's been no print, nozzle check or maintenance \
                 today. Full maintenance runs two head cleanings, a nozzle check and 50 mm of \
                 film, then caps the head: about 2 minutes."
            ))
            .font(type_::BODY)
            .color(txt())
            .w_full()
            .wrap(),
        )
        .children(s.last_maintenance().map(|t| label(format!("Last maintenance: {t}"))))
        .child(
            text("The carriage, the cap and the film will move. Film loaded and you're at the printer?")
                .font(type_::LABEL)
                .color(muted())
                .w_full()
                .wrap(),
        );
    let actions = row()
        .w_full()
        .px(16.0)
        .py(12.0)
        .gap(8.0)
        .center_y()
        .child(
            Button::new("Don't ask again")
                .variant(ButtonVariant::Ghost)
                .control_size(rune_kit::ControlSize::Small)
                .on_press(|s: &mut State| s.daily_never())
                .build(k)
                .key("daily-never"),
        )
        .child(el().grow(1.0))
        .child(
            Button::new("Not today")
                .variant(ButtonVariant::Ghost)
                .on_press(|s: &mut State| s.daily_not_today())
                .build(k)
                .key("daily-not-today"),
        )
        .child(
            Button::new(if overfill {
                "Run anyway"
            } else {
                "Run full maintenance"
            })
            .variant(ButtonVariant::Contrast)
            .on_press(|s: &mut State| s.daily_run())
            .build(k)
            .key("daily-run"),
        );
    Dialog::new("daily-offer", "Start the day with Full maintenance?")
        .width(500.0)
        .fit()
        .body_padded(true)
        .open(true)
        .on_close(|s: &mut State| s.daily_not_today())
        .child(body)
        .footer(actions)
        .build(k, layer);
}

fn full_maint_dialog(s: &State, k: &Kit, layer: &mut Vec<El>) {
    if !s.full_maint_confirm {
        return;
    }
    let step = |n: &str, t: &str, d: &str| {
        row()
            .w_full()
            .gap(10.0)
            .child(
                text(n.to_string())
                    .font(type_::LABEL)
                    .color(muted())
                    .w(18.0),
            )
            .child(
                text(t.to_string())
                    .font(type_::BODY)
                    .color(txt())
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0),
            )
            .child(text(d.to_string()).font(type_::LABEL).color(muted()))
    };
    // The waste bottle near its pause level: the same warning, asked once.
    let overfill = s.waste_overfills(crate::schedule::run_pump_s(&crate::schedule::FULL_STEPS));
    let body = col()
        .w_full()
        .gap(8.0)
        .children(overfill.then(|| {
            notice(
                &format!(
                    "The waste bottle is {} full. Two head cleanings add more waste ink. Run \
                     anyway?",
                    s.waste_pct_words()
                ),
                c(0xe5b94e),
            )
            .key("full-maint-waste-warning")
        }))
        .child(step("1", "Head cleaning", "≈ 40 s"))
        .child(step("2", "Head cleaning again", "≈ 40 s"))
        .child(step("3", "Nozzle check", "≈ 20 s"))
        .child(step("4", "Film 50 mm forward", "≈ 5 s"))
        .child(step("5", "Home & cap", "≈ 5 s"))
        .child(
            text(
                "The carriage, the cap and the film will move, and the pump runs for each \
                 cleaning. Film loaded and you're at the printer? Stop in the status bar \
                 finishes the step that's running, then caps the head.",
            )
            .font(type_::BODY)
            .color(txt())
            .w_full()
            .wrap(),
        );
    let actions = row()
        .w_full()
        .px(16.0)
        .py(12.0)
        .gap(8.0)
        .justify_end()
        .child(
            Button::new("Cancel")
                .variant(ButtonVariant::Ghost)
                .on_press(|s: &mut State| s.full_maint_confirm = false)
                .build(k)
                .key("full-maint-cancel"),
        )
        .child(
            Button::new(if overfill {
                "Run anyway"
            } else {
                "Run full maintenance"
            })
            .variant(ButtonVariant::Contrast)
            .on_press(|s: &mut State| s.confirm_full_maint())
            .build(k)
            .key("full-maint-go"),
        );
    Dialog::new("full-maint-confirm", "Run full maintenance?")
        .description("About 2 minutes, start to capped.")
        .width(520.0)
        .fit()
        .body_padded(true)
        .open(true)
        .on_close(|s: &mut State| s.full_maint_confirm = false)
        .child(body)
        .footer(actions)
        .build(k, layer);
}

fn maint_dialog(s: &State, k: &Kit, layer: &mut Vec<El>) {
    let PrintFlow::MaintConfirm(op) = s.print_flow else {
        return;
    };
    let mut body = col().w_full().gap(8.0);
    // The waste bottle near its pause level: never blocked, asked once.
    let overfill = s.waste_overfills(crate::waste::Waste::pump_of(op));
    if overfill {
        body = body.child(
            notice(
                &format!(
                    "The waste bottle is {} full. {} adds more waste ink. {} anyway?",
                    s.waste_pct_words(),
                    match op {
                        print::MaintOp::PowerFlush => "A power flush",
                        print::MaintOp::LoadInk => "Loading ink",
                        _ => "A head cleaning",
                    },
                    match op {
                        print::MaintOp::PowerFlush => "Flush",
                        print::MaintOp::LoadInk => "Load",
                        _ => "Clean",
                    }
                ),
                c(0xe5b94e),
            )
            .key("maint-waste-warning"),
        );
    }
    let line = |name: &str, what: &str| {
        row()
            .w_full()
            .gap(12.0)
            .child(label(name.to_string()).w(120.0))
            .child(value(what.to_string()).grow(1.0).shrink().wrap())
    };
    for (step, what) in op.steps() {
        body = body.child(line(step, what));
    }
    body = body
        .child(line("Duration", op.duration()))
        .child(line("Pump", op.pump_note()))
        .child(notice(
            "The printer must be started up and idle, with the carriage at home. On any \
             problem the pump stops at once and the head is capped again.",
            c(0x4c8dff),
        ))
        .child(
            text(match op {
                print::MaintOp::Clean => {
                    "The carriage and the cap will move. Nothing in the way and you're at the printer?"
                }
                print::MaintOp::PowerFlush => {
                    "This uses much more ink than a head cleaning. Check the waste ink bottle has room. The carriage and the cap will move; you're at the printer?"
                }
                print::MaintOp::LoadInk => {
                    "The pump will run through the cap. Ink tanks filled and you're at the printer?"
                }
                print::MaintOp::Cut => {
                    "The film will move and the cutter will cross it. Film loaded, hands clear and you're at the printer?"
                }
            })
            .font(type_::BODY)
            .color(txt())
            .w_full()
            .wrap(),
        );
    let actions = row()
        .w_full()
        .px(16.0)
        .py(12.0)
        .gap(8.0)
        .justify_end()
        .child(
            Button::new("Cancel")
                .variant(ButtonVariant::Ghost)
                .on_press(|s: &mut State| s.cancel_maint())
                .build(k)
                .key("maint-cancel"),
        )
        .child(
            Button::new(match (op, overfill) {
                (print::MaintOp::Clean, true) => "Clean anyway",
                (print::MaintOp::PowerFlush, true) => "Flush anyway",
                (print::MaintOp::LoadInk, true) => "Load anyway",
                (print::MaintOp::Clean, false) => "Clean the head",
                (print::MaintOp::PowerFlush, false) => "Power flush",
                (print::MaintOp::LoadInk, false) => "Load ink",
                (print::MaintOp::Cut, _) => "Cut the film",
            })
            .variant(ButtonVariant::Contrast)
            .on_press(|s: &mut State| s.confirm_maint())
            .build(k)
            .key("maint-go"),
        );
    Dialog::new(
        "maint-confirm",
        match op {
            print::MaintOp::Clean => "Clean the print head?",
            print::MaintOp::PowerFlush => "Power flush the print head?",
            print::MaintOp::LoadInk => "Load ink?",
            print::MaintOp::Cut => "Cut the film now?",
        },
    )
    .description(op.summary())
    .width(560.0)
    .fit()
    .body_padded(true)
    .open(true)
    .on_close(|s: &mut State| s.cancel_maint())
    .child(body)
    .footer(actions)
    .build(k, layer);
}

// ── layers + preflight ────────────────────────────────────────────────

fn layer_row(i: usize, it: &Item, s: &State) -> El {
    let selected = s.is_selected(i);
    row()
        .key(format!("item-{i}"))
        .role("button")
        .label(it.name.clone())
        .focusable(true)
        .w_full()
        .gap(10.0)
        .padding(6.0)
        .radius(8.0)
        .center_y()
        .fill(if selected { c(0x23304a) } else { bg_panel() })
        .hover(if selected { c(0x283754) } else { c(0x20242c) })
        .cursor(Cursor::Pointer)
        .child(
            el().size(40.0, 40.0)
                .radius(6.0)
                .fill(paper())
                .pixels_fit(&it.thumb, SurfaceFit::Fit),
        )
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(2.0)
                .child(value(it.name.clone()).max_lines(1))
                .child(label(format!(
                    "{} × {}{}",
                    s.fmt_len(it.w_mm),
                    s.fmt_len(it.h_mm()),
                    match (
                        it.halftone.is_some(),
                        !it.edits.is_identity(),
                        it.text.is_some()
                    ) {
                        (true, _, _) => " · halftone",
                        (_, true, _) => " · edited",
                        (_, _, true) => " · text",
                        _ => "",
                    }
                )))
                .children(it.spot.as_ref().map(|_| {
                    label("Spot white channel found")
                        .color(violet())
                        .max_lines(1)
                })),
        )
        // ⌘ (Ctrl) toggles, ⇧ selects the range from the primary item.
        .on_press(move |s: &mut State, tx: &mut Tx| s.click_item(i, tx.mods(), true))
        // Right-click: Export…, Duplicate, Delete for this design.
        .on_secondary_press(move |s: &mut State, at: rune::PointerPress, _: &mut Tx| {
            if !s.is_selected(i) {
                s.select(Some(i));
            }
            s.export.menu = Some((i, at));
        })
}

/// The Preflight findings as rows with their fixes, `only_issues` leaving
/// out the passed checks (the Print dialog). Empty when nothing is on the
/// sheet.
fn preflight_rows(s: &State, k: &Kit, only_issues: bool) -> El {
    let mut pre = col().w_full().gap(8.0);
    let checks: Vec<_> = s
        .preflight_checks()
        .into_iter()
        .filter(|c| !only_issues || !c.0)
        .collect();
    for (ok, msg, fix) in checks {
        let mut body = col().grow(1.0).shrink().min_w(0.0).gap(6.0).child({
            let line = text(msg).font(type_::LABEL).color(txt()).w_full().wrap();
            match fix {
                Some(crate::PreflightFix::SolidEdges) => line.help(
                    "Semi-transparent pixels around soft edges, shadows and glows. They \
                         print as a speckled white halo around the design."
                        .to_string(),
                ),
                Some(crate::PreflightFix::SelectOverlapping) => line.help(
                    "Opaque pixels of these items are on top of each other, so ink would land \
                     on ink. Overlapping transparent areas are fine."
                        .to_string(),
                ),
                None => line,
            }
        });
        if let Some(crate::PreflightFix::SelectOverlapping) = fix {
            body = body.child(
                Button::new("Select overlapping".to_string())
                    .variant(ButtonVariant::Outline)
                    .control_size(rune_kit::ControlSize::Small)
                    .help(
                        "Ink of these items lands on each other's ink (overlapping transparent \
                         areas are fine). Selects them so you can move one."
                            .to_string(),
                    )
                    .on_press(|s: &mut State, _: &mut Tx| s.select_overlapping())
                    .build(k)
                    .key("preflight-overlap"),
            );
        }
        if let Some(crate::PreflightFix::SolidEdges) = fix {
            body = body.child(
                Button::new("Remove ghost pixels".to_string())
                    .variant(ButtonVariant::Outline)
                    .control_size(rune_kit::ControlSize::Small)
                    .help(
                        "Every pixel becomes fully opaque or fully clear (cutoff 50 %). Undo reverts \
                         it; the cutoff is under Remove background → Edges."
                            .to_string(),
                    )
                    .on_press(|s: &mut State, _: &mut Tx| s.make_edges_solid())
                    .build(k)
                    .key("preflight-solid-edges"),
            );
        }
        pre = pre.child(
            row()
                .w_full()
                .gap(8.0)
                .child(el().size(8.0, 8.0).radius(4.0).mt(4.0).fill(if ok {
                    c(0x4cc38a)
                } else {
                    c(0xe5b94e)
                }))
                .child(body),
        );
    }
    pre
}

/// The Preflight findings with their fixes, opened from `trigger`.
fn preflight_popover(s: &State, k: &Kit, trigger: El, layer: &mut Vec<El>) -> El {
    let body = col()
        .w_full()
        .gap(10.0)
        .padding(12.0)
        .child(text("PREFLIGHT").font(type_::SECTION).color(muted()))
        .child(preflight_rows(s, k, false));
    Popover::new("preflight")
        .trigger(trigger)
        .placement(Placement::BottomEnd)
        .width(300.0)
        .child(body)
        .open(s.preflight_open)
        .on_close(|s: &mut State| s.preflight_open = false)
        .build(k, layer)
}

/// A segment of the control bar: content on a fill, pressable when `on`
/// is given.
fn bar_seg(key: &str, help: String, fill: Color, hover: Color) -> El {
    row()
        .key(key.to_string())
        .h(30.0)
        .px(10.0)
        .gap(6.0)
        .center_y()
        .fill(fill)
        .hover_fill(hover)
        .help(help)
        .help_delay(QUICK_TIP)
}

/// The control bar (top right): the printer menu (status; carriage and
/// film moves, Home & cap) with pause and stop beside it while a job runs,
/// then Preflight joined to Print sheet. Print progress stays in the status
/// bar.
fn control_bar(s: &State, k: &Kit, layer: &mut Vec<El>) -> El {
    if !s.printer_tools() {
        return export_bar(s, k, layer);
    }
    let (dot, status) = link_chip(s);
    let phase = s.print_flow.phase();
    let printing = phase.is_some();
    let printer = row()
        .key("printer-menu")
        .role("button")
        .label(format!("Printer: {status}"))
        .h(30.0)
        .pl(10.0)
        .pr(8.0)
        .gap(8.0)
        .center_y()
        .cursor(Cursor::Pointer)
        .hover_fill(c(0x2f3540))
        .child(el().size(8.0, 8.0).radius(4.0).fill(c(dot)))
        .child(text(status).font(type_::LABEL).color(txt()).max_lines(1))
        .child(rune::icon(&icons::CHEVRON, 12.0).color(muted()))
        .help("Printer: carriage and film moves, Home & cap".to_string())
        .help_delay(QUICK_TIP)
        .on_press(|s: &mut State| s.jog_open = !s.jog_open);
    let mut group = row()
        .key("printer-group")
        .center_y()
        .fill(c(0x262b35))
        .clip_rounded(7.0)
        .child(jog_menu(s, k, printer, layer));
    if !printing {
        group = group.children(quick_moves(s));
    }
    if printing {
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
        let sep = || el().w(1.0).h(18.0).fill(c(0x3a404c));
        let mut pause = bar_seg("pause", pause_help.to_string(), c(0x262b35), c(0x2f3540))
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
        group = group
            .child(sep())
            .child(pause)
            .child(sep())
            .child(clean)
            .child(sep())
            .child(stop);
    }
    // Preflight joined to Print.
    let idle = matches!(s.print_flow, PrintFlow::Idle);
    let check = preflight_chip(s, k, layer, "before printing", "ready to print");
    // Print sheet ▾: Print now while the printer is free, else the sheet
    // joins the queue; the ▾ menu has both and "Add copies…".
    let has_items = !s.items.is_empty();
    let free = idle && s.idle();
    // The M1630 still on the Lancelot driver can't print (a printer on the
    // computer's own driver can).
    let blocked = s
        .driver_blocked()
        .filter(|_| s.sheet_sys_printer().is_none());
    let can_print = has_items && blocked.is_none();
    let help = if !has_items {
        "Add artwork first".to_string()
    } else if let Some(b) = blocked {
        b.to_string()
    } else if free {
        format!(
            "Plan the job, then print it on the {} (⌘P) · ▾ for the queue",
            s.prefs.prefs.printer_model.map_or("printer", |m| m.label())
        )
    } else {
        "The printer is busy: adds this sheet to the queue (⇧⌘P)".to_string()
    };
    let mut print_seg = bar_seg(
        "print",
        help,
        if can_print { c(0xf2f3f5) } else { c(0x3a3f4a) },
        if can_print { c(0xfafbfc) } else { c(0x3a3f4a) },
    )
    .px(14.0)
    .child(text("Print sheet").font(type_::LABEL).color(if can_print {
        c(0x111317)
    } else {
        muted()
    }));
    if can_print {
        print_seg = print_seg
            .role("button")
            .label("Print sheet")
            .cursor(Cursor::Pointer)
            .on_press(|s: &mut State| {
                if s.idle() {
                    s.request_print()
                } else {
                    s.add_to_queue()
                }
            });
    }
    let more = bar_seg(
        "print-more",
        "Add to queue, Print now, copies".to_string(),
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
    let action = row()
        .key("print-group")
        .center_y()
        .clip_rounded(7.0)
        .children(check)
        .child(print_seg)
        .child(more);
    row()
        .key("control-bar")
        .gap(6.0)
        .padding(4.0)
        .radius(10.0)
        .fill(bg_app())
        .border(1.0, c(0x2a2e37))
        .center_y()
        .child(group)
        .child(action)
}

/// Design only (printer tools off): Preflight joined to Export… (File ›
/// Export…) in place of the printer menu and Print sheet; Print sheet
/// for the system printers once one is added.
fn export_bar(s: &State, k: &Kit, layer: &mut Vec<El>) -> El {
    let check = preflight_chip(s, k, layer, "before exporting", "ready to export");
    let has_items = !s.items.is_empty();
    let mut export = bar_seg(
        "export",
        if has_items {
            "Export print-ready files for another printer or a transfer vendor (⌘E)"
        } else {
            "Add artwork first"
        }
        .to_string(),
        if has_items { c(0xf2f3f5) } else { c(0x3a3f4a) },
        if has_items { c(0xfafbfc) } else { c(0x3a3f4a) },
    )
    .px(14.0)
    .child(
        text("Export…")
            .font(type_::LABEL)
            .color(if has_items { c(0x111317) } else { muted() }),
    );
    if has_items {
        export = export
            .role("button")
            .label("Export…")
            .cursor(Cursor::Pointer)
            .on_press(|s: &mut State| s.open_export());
    }
    // A system printer added: Print sheet returns next to Export….
    let print = s.desktop_print_only().then(|| {
        let mut seg = bar_seg(
            "print-desktop",
            if has_items {
                "Print the sheet on a printer on this computer (⌘P)"
            } else {
                "Add artwork first"
            }
            .to_string(),
            if has_items { c(0xdadde2) } else { c(0x343944) },
            if has_items { c(0xeceef1) } else { c(0x343944) },
        )
        .px(14.0)
        .border_sides([0.0, 0.0, 0.0, 1.0], c(0xb9bdc4))
        .child(text("Print sheet").font(type_::LABEL).color(if has_items {
            c(0x111317)
        } else {
            muted()
        }));
        if has_items {
            seg = seg
                .role("button")
                .label("Print sheet")
                .cursor(Cursor::Pointer)
                .on_press(|s: &mut State| s.request_print());
        }
        seg
    });
    row()
        .key("control-bar")
        .gap(6.0)
        .padding(4.0)
        .radius(10.0)
        .fill(bg_app())
        .border(1.0, c(0x2a2e37))
        .center_y()
        .child(
            row()
                .key("export-group")
                .center_y()
                .clip_rounded(7.0)
                .children(check)
                .child(export)
                .children(print),
        )
}

/// The Preflight chip (issues or a check mark) and its popover.
fn preflight_chip(
    s: &State,
    k: &Kit,
    layer: &mut Vec<El>,
    before: &str,
    ready: &str,
) -> Option<El> {
    let issues = s.preflight_checks().iter().filter(|c| !c.0).count();
    (!s.items.is_empty()).then(|| {
        let (fill, hover, ink, icon, count, help) = if issues > 0 {
            (
                c(0x3a3220),
                c(0x463c26),
                c(0xe5b94e),
                &icons::WARN,
                Some(issues),
                format!(
                    "Preflight: {issues} {} {before}",
                    if issues == 1 { "issue" } else { "issues" }
                ),
            )
        } else {
            (
                c(0x1f3328),
                c(0x26402f),
                c(0x4cc38a),
                &icons::CHECK,
                None,
                format!("Preflight: {ready}"),
            )
        };
        let seg = bar_seg("preflight-chip", help.clone(), fill, hover)
            .role("button")
            .label(help)
            .cursor(Cursor::Pointer)
            .child(rune::icon(icon, 15.0).color(ink))
            .children(count.map(|n| text(n.to_string()).font(type_::LABEL).color(ink)))
            .on_press(|s: &mut State| s.preflight_open = !s.preflight_open);
        preflight_popover(s, k, seg, layer)
    })
}

fn layers(s: &State, k: &Kit) -> El {
    let mut list = col().w_full().gap(2.0).px(8.0);
    for (i, it) in s.items.iter().enumerate() {
        list = list.child(layer_row(i, it, s));
    }
    if s.items.is_empty() {
        list = list.child(label("Nothing on the sheet yet").px(6.0));
    }
    col()
        .key("layers")
        .w(248.0)
        .h_full()
        .fill(bg_panel())
        .border_sides([0.0, 1.0, 0.0, 0.0], line())
        .child(
            row()
                .w_full()
                .px(14.0)
                .pt(12.0)
                .pb(8.0)
                .center_y()
                .child(
                    text(format!("ON THIS SHEET · {}", s.items.len()))
                        .font(type_::SECTION)
                        .color(muted())
                        .grow(1.0),
                )
                .child(
                    IconButton::new(&icons::ADD)
                        // A soft fill while the sheet is empty: where artwork comes from.
                        .variant(if s.items.is_empty() {
                            rune_kit::IconButtonVariant::Neutral
                        } else {
                            rune_kit::IconButtonVariant::Ghost
                        })
                        .help("Add artwork".to_string())
                        .on_press(|_: &mut State, tx: &mut Tx| open_dialog(tx))
                        .build(k)
                        .key("layers-add"),
                ),
        )
        .child(
            col()
                .w_full()
                .grow(1.0)
                .shrink()
                .min_h(0.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(list),
        )
}

// ── canvas ────────────────────────────────────────────────────────────

fn view_layer<'a>(s: &State, p: &'a crate::Preview) -> &'a rune::Pixels {
    match s.layer {
        0 => p.garment_px(s.print.garment),
        1 => &p.layers[4],
        n => &p.layers[n - 2],
    }
}

/// The garment color behind the artwork when the sheet is previewed on a
/// garment: in the Image view (halftones and knockouts show the shirt) and
/// in the Print view's composite (the soft proof on the shirt).
pub fn garment_backdrop(s: &State) -> Option<Color> {
    s.print
        .garment
        .filter(|_| s.shows_image() || s.layer == 0)
        .map(crate::view_edit::rgb_color)
}

/// What item `i` shows in the current preview mode (the canvas and the
/// navigator): Before while the tool bar compares, the edited art in Image
/// mode or while editing, else its print preview layer (`None` until
/// that's rendered).
pub fn item_pixels<'a>(s: &'a State, i: usize, it: &'a Item) -> Option<&'a rune::Pixels> {
    if s.compare.mode == crate::compare::Compare::Before
        && let Some(p) = s.before_pixels(i)
    {
        Some(p)
    } else if s.shows_image() {
        Some(&it.art)
    } else {
        it.preview.as_ref().map(|p| view_layer(s, p))
    }
}

fn placed(i: usize, it: &Item, s: &State) -> [El; 3] {
    let z = s.zoom;
    let (x, y, w, h) = (it.x_mm * z, it.y_mm * z, it.w_mm * z, it.h_mm() * z);
    let selected = s.is_selected(i);
    let multi = s.is_multi();
    let sel = if s.tool == Tool::Halftone {
        violet()
    } else {
        select_col()
    };
    let picking = matches!(s.tool, Tool::Eyedropper | Tool::RemoveBg | Tool::Wand)
        || (s.tool == Tool::Adjust && s.tools.pick != crate::tools::Pick::None)
        || matches!(s.tools.pick, crate::tools::Pick::Color(_));
    let mut body = el()
        .key(format!("placed-{i}"))
        .role("img")
        .label(it.name.clone())
        .absolute(x, y)
        .size(w, h)
        .cursor(if picking {
            Cursor::Crosshair
        } else if s.tool == Tool::Text {
            Cursor::Text
        } else {
            Cursor::Pointer
        });
    body = match item_pixels(s, i, it) {
        Some(p) => {
            // Past one image pixel per screen point, show pixels as squares
            // (nearest neighbor), not a blurred upscale.
            let b = body.pixels_fit(p, SurfaceFit::Fill);
            if w > p.size().0 as f32 * 1.5 {
                b.image_filter(rune::ImageFilter::Nearest)
            } else {
                b
            }
        }
        None => body
            .fill(c(0x2f333c))
            .pixels_fit(&it.thumb, SurfaceFit::Fit),
    };
    // The design's own pixels where the display copy is coarser than the
    // screen (Image view and editing tools): a full-resolution crop of the
    // part on screen only.
    if let Some(crop) = hires_crop(s, i, it, [x, y, w, h]) {
        body = body.child(crop);
    }
    let body = body.on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| {
        let z = s.zoom;
        let (u, v) = (d.x / d.w.max(1.0), d.y / d.h.max(1.0));
        match (s.tool, d.phase) {
            // The color picker's eyedropper, armed: whatever the tool.
            (_, Phase::Down) if matches!(s.tools.pick, crate::tools::Pick::Color(_)) => {
                s.picker_sample(i, u, v)
            }
            (_, _) if matches!(s.tools.pick, crate::tools::Pick::Color(_)) => {}
            // Picking tools act on the pixel under the pointer.
            (Tool::Eyedropper, Phase::Down) => s.pick_color(i, u, v),
            (Tool::Adjust, Phase::Down) if s.tools.pick != crate::tools::Pick::None => {
                s.pick_replace(i, u, v)
            }
            // Shift-click adds an area; a plain click replaces the selected one.
            (Tool::RemoveBg, Phase::Down) => s.remove_bg_at(i, u, v, false, tx.mods().shift),
            (Tool::Wand, Phase::Down) => s.remove_bg_at(i, u, v, true, tx.mods().shift),
            (Tool::Eyedropper | Tool::RemoveBg | Tool::Wand | Tool::Pan, _) => {}
            // The Text tool never moves artwork: a click in text places the
            // caret (a drag selects); anywhere else it starts new text.
            (Tool::Text, phase) => {
                let is_text = s.items[i].text.is_some();
                let at = [s.items[i].x_mm + d.x / z, s.items[i].y_mm + d.y / z];
                match phase {
                    Phase::Down if is_text => s.text_click(i, u, v, tx.mods().shift),
                    Phase::Down => s.text_press(at),
                    Phase::Move if s.text_draft.is_some() => s.text_drag_to(at),
                    Phase::Move => s.text_drag_select(i, u, v),
                    Phase::Up if s.text_draft.is_some() => {
                        s.text_drag_to(at);
                        s.text_release();
                    }
                    Phase::Up => {}
                }
            }
            // The crop box has its own handles; a click picks the item.
            (Tool::Crop, Phase::Down) => {
                if s.primary() != Some(i) || s.is_multi() {
                    s.select(Some(i));
                }
            }
            (Tool::Crop, _) => {}
            (_, Phase::Down) => {
                let m = tx.mods();
                let modded = m.shift || m.cmd || m.ctrl;
                // A plain click inside a group keeps the group (to drag it);
                // released without moving, it picks just this item.
                let collapse = !modded && s.is_multi() && s.is_selected(i);
                if modded {
                    s.click_item(i, m, false);
                } else if !s.is_selected(i) {
                    s.select(Some(i));
                }
                if !s.is_selected(i) {
                    // ⇧-click took it out of the selection: nothing to drag.
                    return;
                }
                let Some(b) = s.selection_bounds() else {
                    return;
                };
                s.begin_gesture();
                s.gesture = Some(Gesture::Move {
                    x: b[0],
                    y: b[1],
                    collapse: collapse.then_some(i),
                });
            }
            (_, Phase::Move) => {
                if let (Some(Gesture::Move { x, y, .. }), Some(b)) =
                    (s.gesture, s.selection_bounds())
                {
                    // The whole selection moves with the pointer, as a
                    // group, snapping unless ⌘ / Ctrl is held.
                    let off = crate::snap::bypass(tx.mods());
                    let to = s.snap_move_to([x + d.dx / z, y + d.dy / z], off);
                    s.move_selection(to[0] - b[0], to[1] - b[1]);
                }
            }
            (_, Phase::Up) => {
                let moved = d.dx != 0.0 || d.dy != 0.0;
                s.snap_guides.clear();
                if let Some(Gesture::Move { collapse, .. }) = s.gesture.take() {
                    s.end_gesture_as(moved, "Move");
                    if let (false, Some(j)) = (moved, collapse) {
                        s.select(Some(j));
                    }
                }
            }
        }
    });
    let hs = if s.primary() == Some(i) && !multi && s.tool != Tool::Crop {
        10.0
    } else {
        0.0
    };
    let handle = el()
        .key(format!("handle-{i}"))
        .role("button")
        .label("Resize")
        .absolute(x + w - 5.0, y + h - 5.0)
        .size(hs, hs)
        .radius(2.0)
        .fill(c(0xffffff))
        .border(1.5, sel)
        .cursor(Cursor::Pointer)
        .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| {
            let z = s.zoom;
            match d.phase {
                Phase::Down => {
                    s.begin_gesture();
                    s.gesture = Some(Gesture::Resize {
                        w: s.items[i].w_mm,
                        h: s.items[i].h_mm(),
                    })
                }
                Phase::Move => {
                    if let Some(Gesture::Resize { w, h }) = s.gesture {
                        // Like Figma: Shift keeps the proportions when they're
                        // unlocked and frees them when locked.
                        let free = s.items[i].aspect_locked() == tx.mods().shift;
                        let (nw, nh) = (w + d.dx / z, h + d.dy / z);
                        // Snap the far corner (unless ⌘ / Ctrl is held).
                        let ratio = if free {
                            None
                        } else if s.items[i].aspect_locked() {
                            Some(s.items[i].h_mm() / s.items[i].w_mm.max(0.01))
                        } else {
                            Some(h / w.max(0.01))
                        };
                        let want = [nw, ratio.map_or(nh, |k| nw * k)];
                        let [nw, nh] = s.snap_size(i, want, ratio, crate::snap::bypass(tx.mods()));
                        if free {
                            if s.items[i].aspect_locked() {
                                s.items[i].h_free = Some(h);
                            }
                            s.set_size(nw, nh, false);
                        } else if s.items[i].aspect_locked() {
                            s.set_width(nw, false);
                        } else {
                            s.set_size(nw, nw * h / w.max(0.01), false);
                        }
                    }
                }
                Phase::Up => {
                    s.gesture = None;
                    s.snap_guides.clear();
                    let w = s.items[i].w_mm;
                    s.set_width(w, true);
                    s.end_gesture_as(d.dx != 0.0 || d.dy != 0.0, "Resize");
                }
            }
        });
    // The selection outline sits over the artwork (an opaque photo would
    // hide a border drawn on the image itself). In a group each item gets a
    // quiet outline; the group box goes on top.
    let outline = el()
        .key(format!("outline-{i}"))
        .absolute(x, y)
        .size(w, h)
        .inert();
    // Items whose ink overlaps another's get a red outline (Preflight).
    let inked_over = s.ink_overlaps().iter().any(|&(a, b)| a == i || b == i);
    let outline = match (selected, multi) {
        (false, _) if inked_over => outline.border(1.5, c(0xe5484d)),
        (false, _) => outline,
        (true, true) => outline.border(1.0, sel.alpha(0.6)),
        (true, false) => outline.border(1.5, sel),
    };
    [body, outline, handle]
}

/// With several items selected: their bounding box (no handles: groups
/// move but don't scale).
fn group_box(s: &State) -> Option<El> {
    if !s.is_multi() {
        return None;
    }
    let b = s.selection_bounds()?;
    let z = s.zoom;
    let (x, y, w, h) = (b[0] * z, b[1] * z, b[2] * z, b[3] * z);
    Some(
        el().key("group-box")
            .absolute(x, y)
            .size(w, h)
            .border(1.5, select_col())
            .inert(),
    )
}

/// The rubber band while a marquee drag is on.
fn marquee_box(s: &State) -> Option<El> {
    let m = s.marquee.as_ref().filter(|m| m.moved)?;
    let r = m.rect();
    let z = s.zoom;
    Some(
        el().key("marquee")
            .absolute(r[0] * z, r[1] * z)
            .size(r[2] * z, r[3] * z)
            .fill(select_col().alpha(0.12))
            .border(1.0, select_col())
            .inert(),
    )
}

/// The Text tool on the canvas: the box being drawn out, and for the text
/// being edited its frame, the selection and the blinking caret (all from
/// the text's layout, so they line up with the letters at any stretch).
fn text_overlay(s: &State) -> Vec<El> {
    let z = s.zoom;
    let mut out = Vec::new();
    if let Some(d) = s.text_draft {
        let (x0, y0) = (d[0].min(d[2]), d[1].min(d[3]));
        let (w, h) = ((d[2] - d[0]).abs(), (d[3] - d[1]).abs());
        if w * z >= 4.0 || h * z >= 4.0 {
            out.push(
                el().key("text-draft")
                    .absolute(x0 * z, y0 * z)
                    .size(w * z, h * z)
                    .border(1.0, select_col())
                    .inert(),
            );
        }
    }
    let (Some((i, l)), Some(e)) = (s.edit_layout(), s.text_editing.as_ref()) else {
        return out;
    };
    let it = &s.items[i];
    let [mx, my] = s.text_px_mm(i);
    let at = |x: f32, y: f32| ((it.x_mm + x * mx) * z, (it.y_mm + y * my) * z);
    let (fx, fy) = at(0.0, 0.0);
    out.push(
        el().key("text-frame")
            .absolute(fx, fy)
            .size(l.w as f32 * mx * z, l.h as f32 * my * z)
            .border(1.0, select_col().alpha(0.7))
            .inert(),
    );
    let (a, b) = e.cur.range();
    if a < b {
        for (n, line) in l.lines.iter().enumerate() {
            let (s0, s1) = (a.max(line.start), b.min(line.end));
            // A selected line break shows as a sliver at the line's end.
            let breaks = b > line.end && a <= line.end && n + 1 < l.lines.len();
            if s0 >= s1 && !breaks {
                continue;
            }
            let x0 = line.xs[s0.min(line.end) - line.start];
            let x1 =
                line.xs[s1.max(s0).min(line.end) - line.start] + if breaks { 6.0 } else { 0.0 };
            let (px, py) = at(x0, line.top);
            out.push(
                el().key(format!("text-sel-{n}"))
                    .absolute(px, py)
                    .size(
                        ((x1 - x0) * mx * z).max(1.0),
                        (line.bottom - line.top) * my * z,
                    )
                    .fill(select_col().alpha(0.35))
                    .inert(),
            );
        }
    } else if s.caret_on {
        let (x, top, bottom) = l.caret(e.cur.caret);
        let (px, py) = at(x, top);
        out.push(
            el().key("text-caret")
                .absolute(px - 1.0, py)
                .size(2.0, ((bottom - top) * my * z).max(6.0))
                .fill(select_col())
                .inert(),
        );
    }
    out
}

fn canvas(s: &State, k: &Kit) -> El {
    let z = s.zoom;
    let len = s.length_mm();
    // On a garment, the whole sheet is the shirt; each design composites
    // over it (knocked-out areas show the garment).
    let fill = if !s.shows_image() && matches!(s.layer, 2..=5) {
        paper()
    } else if let Some(g) = garment_backdrop(s) {
        g
    } else {
        film()
    };
    let o = s.sheet_origin();
    let hand = s.hand_active();
    let mut sheet = el()
        .key("sheet")
        .absolute(o[0], o[1])
        .size(s.roll_mm * z, len * z)
        .fill(fill)
        .border(1.0, c(0x3a3f4a))
        // A drag on the empty sheet draws a marquee; a click deselects.
        // With the Text tool, a click starts new text and a drag a text box.
        .on_drag(|s: &mut State, d: &mut Drag, tx: &mut Tx| {
            let m = tx.mods();
            let z = s.zoom;
            if s.tool == Tool::Text {
                let at = [d.x / z, d.y / z];
                match d.phase {
                    Phase::Down => s.text_press([d.start_x / z, d.start_y / z]),
                    Phase::Move => s.text_drag_to(at),
                    Phase::Up => {
                        s.text_drag_to(at);
                        s.text_release();
                    }
                }
                return;
            }
            s.marquee_drag(
                d.phase,
                [d.start_x / z, d.start_y / z],
                [d.x / z, d.y / z],
                m.shift || m.cmd || m.ctrl,
            );
        });
    if hand {
        // The hand pans: presses go past the sheet and its items to the stage.
        sheet = sheet.inert();
    } else if s.tool == Tool::Text {
        sheet = sheet.cursor(Cursor::Text);
    }
    // The grid under the artwork (View › Show Grid).
    sheet = sheet.children(crate::snap::grid(s));
    // Artwork first, then every outline and handle above all of it.
    let parts: Vec<[El; 3]> = s
        .items
        .iter()
        .enumerate()
        .map(|(i, it)| placed(i, it, s))
        .collect();
    let mut overlays = Vec::new();
    for [b, o, h] in parts {
        sheet = sheet.child(b);
        overlays.push(o);
        overlays.push(h);
    }
    sheet = sheet.children(overlays);
    if let (Tool::Crop, Some(i)) = (s.tool, s.primary()) {
        sheet = sheet.children(view_edit::crop_overlay(s, i));
    }
    if let (Tool::RemoveBg | Tool::Wand, Some(i)) = (s.tool, s.primary()) {
        sheet = sheet.children(view_edit::bg_pins(s, i));
    }
    // Before / Split (the tool bar's compare): view only.
    sheet = sheet.children(view_edit::compare_overlay(s));
    // The knockout's pink highlight (Halftone tool, Tune): view only.
    sheet = sheet.children(crate::view_halftone::highlight_overlay(s));
    sheet = sheet
        .children(group_box(s))
        .children(marquee_box(s))
        .children(text_overlay(s))
        .children(crate::snap::overlay(s))
        .children(crate::view_shirt::canvas_overlay(s));

    let body = {
        let panning = matches!(s.gesture, Some(Gesture::Pan { .. }));
        let stage = el()
            .key("stage")
            .w_full()
            .grow(1.0)
            .shrink()
            .min_h(0.0)
            .clip_rounded(0.0)
            .cursor(if panning {
                Cursor::Grabbing
            } else if hand {
                Cursor::Grab
            } else {
                Cursor::Default
            })
            .on_layout(|s: &mut State, r: [f32; 4]| s.view_size = [r[2], r[3]])
            // Scrolling / two-finger trackpad pans; pinch or Ctrl + scroll zooms
            // about the pointer.
            // Instant: the sheet stays under the fingers rather than easing.
            .on_wheel(|s: &mut State, ev: WheelEvent, tx: &mut Tx| {
                s.pan_by(ev.dx, ev.dy);
                tx.instant();
                true
            })
            .on_magnify(|s: &mut State, ev: MagnifyEvent, tx: &mut Tx| {
                s.zoom_at(1.0 + ev.delta, [ev.x, ev.y]);
                tx.instant();
                true
            })
            // Middle drag pans with any tool; so does a primary drag with the
            // hand (the sheet is inert then, so presses land here).
            .pointer_buttons([PointerButton::Middle])
            .on_drag(|s: &mut State, d: &mut Drag, tx: &mut Tx| {
                let starts = tx.button() == PointerButton::Middle || s.hand_active();
                if s.tool == Tool::Text && !starts {
                    // Beside the sheet: just stop editing.
                    if d.phase == Phase::Down {
                        s.commit_text_edit();
                    }
                    return;
                }
                if d.phase == Phase::Down && !starts {
                    // A primary press beside the sheet starts a marquee too.
                    let m = tx.mods();
                    let at = |x: f32, y: f32| {
                        crate::pan::to_sheet_mm([x, y], s.pan, s.ruler_w(), s.zoom)
                    };
                    let (a, b) = (at(d.start_x, d.start_y), at(d.x, d.y));
                    s.marquee_drag(d.phase, a, b, m.shift || m.cmd || m.ctrl);
                } else if s.marquee.is_some() {
                    let at = |x: f32, y: f32| {
                        crate::pan::to_sheet_mm([x, y], s.pan, s.ruler_w(), s.zoom)
                    };
                    let (a, b) = (at(d.start_x, d.start_y), at(d.x, d.y));
                    s.marquee_drag(d.phase, a, b, false);
                } else {
                    s.pan_drag(d.phase, d.dx, d.dy);
                    tx.instant();
                }
            })
            .children(film_strips(s, o))
            .child(sheet);
        if s.rulers {
            stage.children(view_edit::rulers(s, o))
        } else {
            stage
        }
    };

    col()
        .key("canvas")
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .h_full()
        .fill(bg_canvas())
        .child(col().w_full().grow(1.0).shrink().min_h(0.0).child(body))
        .children(empty_drop_zone(s, k))
        .children(add_more_hint(s, k))
        .children(crate::view_queue::toast(s))
        .children(drop_over(s))
}

/// The canvas's size, or a stand-in before the first layout.
fn canvas_size(s: &State) -> [f32; 2] {
    let [w, h] = s.view_size;
    [
        if w > 1.0 { w } else { 820.0 },
        if h > 1.0 { h } else { 640.0 },
    ]
}

/// An empty sheet: a quiet drop zone on the film saying what to do.
fn empty_drop_zone(s: &State, k: &Kit) -> Option<El> {
    if !s.items.is_empty() {
        return None;
    }
    let [w, h] = canvas_size(s);
    let (zw, zh) = (400.0f32.min(w - 32.0), 228.0);
    Some(
        col()
            .key("empty-drop")
            .absolute((w - zw) / 2.0, ((h - zh) / 2.0).max(16.0))
            .w(zw)
            .padding(24.0)
            .gap(8.0)
            .center()
            .radius(14.0)
            .border(1.5, c(0x3a404c))
            .fill(c(0x17191e).alpha(0.92))
            .child(icon(&icons::DOWNLOAD, 28.0).color(muted()))
            .child(text("Drop images here").font(type_::TITLE).color(txt()))
            .child(
                text(
                    "or click + Add artwork\nPNG, JPG, TIFF, PDF, SVG, HEIC · folders and ZIP too",
                )
                .font(type_::LABEL)
                .color(muted())
                .w_full()
                .wrap()
                .center(),
            )
            .child(
                Button::new("Add artwork")
                    .variant(ButtonVariant::Contrast)
                    .leading_with(|col| icon(&icons::ADD, 14.0).color(col))
                    .on_press(|_: &mut State, tx: &mut Tx| open_dialog(tx))
                    .build(k)
                    .key("empty-add")
                    .mt(6.0),
            ),
    )
}

/// After the first design: a one-time hint on how to add more.
fn add_more_hint(s: &State, k: &Kit) -> Option<El> {
    if !s.add_more_hint() {
        return None;
    }
    let [w, h] = canvas_size(s);
    let cw = (w - 32.0).min(560.0);
    Some(
        row()
            .key("add-more-hint")
            .role("note")
            .absolute((w - cw) / 2.0, (h - 118.0).max(16.0))
            .w(cw)
            .gap(12.0)
            .px(14.0)
            .py(12.0)
            .radius(10.0)
            .fill(c(0x1d2027))
            .border(1.0, c(0x3a404c))
            .child(icon(&icons::ADD, 16.0).color(c(0x8cc3ff)))
            .child(
                col()
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0)
                    .gap(4.0)
                    .child(
                        text("Add more designs with + or drag them onto the sheet.")
                            .font(type_::BODY)
                            .color(txt())
                            .w_full()
                            .wrap(),
                    )
                    .child(
                        text("Need several of one? Use Copies in the right panel. Auto-nest packs them for you.")
                            .font(type_::LABEL)
                            .color(muted())
                            .w_full()
                            .wrap(),
                    )
                    .child(
                        row()
                            .gap(8.0)
                            .mt(6.0)
                            .child(
                                Button::new("Add artwork")
                                    .variant(ButtonVariant::Outline)
                                    .control_size(rune_kit::ControlSize::Small)
                                    .leading_with(|col| icon(&icons::ADD, 14.0).color(col))
                                    .on_press(|_: &mut State, tx: &mut Tx| open_dialog(tx))
                                    .build(k)
                                    .key("hint-add"),
                            )
                            .child(
                                Button::new("Add copies…")
                                    .variant(ButtonVariant::Outline)
                                    .control_size(rune_kit::ControlSize::Small)
                                    .leading_with(|col| icon(&icons::COPIES, 14.0).color(col))
                                    .on_press(|s: &mut State| s.add_more_hint_copies())
                                    .build(k)
                                    .key("hint-copies"),
                            ),
                    ),
            )
            .child(
                IconButton::new(&icons::CLOSE)
                    .variant(rune_kit::IconButtonVariant::Ghost)
                    .help("Don't show this again".to_string())
                    .size_px(24.0, 24.0)
                    .on_press(|s: &mut State| s.add_more_hint_close())
                    .build(k)
                    .key("hint-close"),
            ),
    )
}

/// Files dragged over the window: the canvas lights up as the drop target.
fn drop_over(s: &State) -> Option<El> {
    let n = s.drop_over?;
    let [w, h] = canvas_size(s);
    let files = match n {
        0 => String::new(),
        1 => "1 file".to_string(),
        n => format!("{n} files"),
    };
    Some(
        col()
            .key("drop-over")
            .absolute(6.0, 6.0)
            .size(w - 12.0, h - 12.0)
            .radius(10.0)
            .border(2.0, select_col())
            .fill(select_col().alpha(0.14))
            .center()
            .inert()
            .child(
                col()
                    .px(18.0)
                    .py(12.0)
                    .gap(3.0)
                    .center()
                    .radius(10.0)
                    .fill(c(0x1d2027))
                    .border(1.0, select_col())
                    .child(
                        text("Drop to add to the sheet")
                            .font(type_::TITLE)
                            .color(txt()),
                    )
                    .children(
                        (!files.is_empty()).then(|| text(files).font(type_::LABEL).color(muted())),
                    ),
            ),
    )
}

// ── inspector ─────────────────────────────────────────────────────────

fn section(i: usize, s: &State, body: El, extra: Option<String>) -> El {
    let open = !s.collapsed[i];
    view_kit::section(
        view_kit::header(format!("sec-{i}"), SECTIONS[i], open, extra, move |s| {
            s.collapsed[i] = !s.collapsed[i]
        }),
        open,
        body,
    )
}

fn num_field(i: usize, name: &'static str, s: &State, k: &Kit) -> El {
    // A group's size is its bounds: shown, not typed (groups move, not scale).
    let read_only = s.is_multi() && i >= 2;
    NumberField::new(&s.fields[i])
        .label(name)
        .prefix(name)
        .suffix(s.unit())
        .range(0.0..=5000.0)
        .step(if s.inch { 0.01 } else { 1.0 })
        .decimals(if s.inch { 2 } else { 0 })
        .scrub(!read_only)
        .read_only(read_only)
        .text_style(view_kit::BODY)
        .height(view_kit::CONTROL_H)
        .on_edit(move |s: &mut State| &mut s.fields[i])
        .on_commit(move |s: &mut State, v| s.commit_field(i, v))
        .build(k)
        .w_full()
}

/// W and H with the proportions lock between them (like Figma): locked,
/// the height follows the width; unlocked, they're independent.
pub(crate) fn size_fields(s: &State, k: &Kit, it: &crate::Item) -> El {
    let locked = it.aspect_locked() || s.is_multi();
    let lock = IconButton::new(if locked { &icons::LINK } else { &icons::UNLINK })
        .variant(rune_kit::IconButtonVariant::Ghost)
        .help(
            if locked {
                "Proportions locked: the height follows the width. Click to set width and height freely."
            } else {
                "Proportions unlocked: width and height are independent. Click to lock them."
            }
            .to_string(),
        )
        .pressed(!locked)
        .disabled(s.is_multi())
        .on_press(|s: &mut State| s.toggle_aspect_lock())
        .build(k)
        .help_delay(QUICK_TIP)
        .key("aspect-lock");
    row()
        .w_full()
        .gap(4.0)
        .center_y()
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .child(num_field(2, "W", s, k)),
        )
        .child(lock)
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .child(num_field(3, "H", s, k)),
        )
}

fn arrange(s: &State, k: &Kit, layer: &mut Vec<El>) -> El {
    let Some(it) = s.item() else {
        return view_kit::empty(
            "Select an item on the sheet, or drag across the sheet to select several.",
        );
    };
    let head = if s.is_multi() {
        row()
            .w_full()
            .min_h(20.0)
            .gap(8.0)
            .center_y()
            .child(
                view_kit::value(format!("{} items selected", s.selection.len()))
                    .grow(1.0)
                    .key("arrange-title"),
            )
            .child(view_kit::label("⇧-click adds"))
    } else {
        row().w_full().min_h(20.0).gap(8.0).center_y().child(
            view_kit::value(it.name.clone())
                .max_lines(1)
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .key("arrange-title"),
        )
    };
    // Position, size, alignment and stacking live in the options bar (Select
    // and Hand show it); Layout keeps what only it has: resolution and copies.
    view_kit::rows()
        .child(head)
        .children((!s.is_multi()).then(|| crate::view_tools::upscale_compact(s, k, layer)))
        .child(view_kit::divider())
        .child(crate::view_gang::arrange_rows(s, k))
}

/// An ink adjustment as it reads: "±0%" (no change), "+10%", "−15%".
fn ink_adjust(v: i32) -> String {
    if v == 0 {
        "±0%".into()
    } else {
        view_kit::fmt_value(v as f32, 1.0, "%", true)
    }
}

fn ink_volume(s: &State, k: &Kit) -> El {
    let total = s.print.ink_volume.iter().sum::<i32>() / 4;
    // Total moves all four channels together, keeping their differences.
    let mut body = view_kit::rows().child(
        SliderRow::new(
            "ink-total",
            "Total",
            total as f32,
            -50.0..=50.0,
            |s: &mut State, v, done| {
                let cur = s.print.ink_volume.iter().sum::<i32>() / 4;
                let d = v.round() as i32 - cur;
                let shift = |p: &mut crate::Print| {
                    for x in &mut p.ink_volume {
                        *x = (*x + d).clamp(-50, 50);
                    }
                };
                if done {
                    s.set_print(shift)
                } else {
                    shift(&mut s.print)
                }
            },
        )
        .step(5.0)
        .unit("%")
        .bipolar()
        .default(0.0)
        .shown(ink_adjust(total))
        .help("Raise or lower all four inks together (±0% = as the profile prints)")
        .build(s, k),
    );
    for (ch, &(name, hex)) in INKS.iter().take(4).enumerate() {
        let v = s.print.ink_volume[ch];
        body = body.child(
            SliderRow::new(
                format!("ink-{ch}"),
                name,
                v as f32,
                -50.0..=50.0,
                move |s: &mut State, v, done| {
                    if done {
                        s.set_print(|p| p.ink_volume[ch] = v.round() as i32)
                    } else {
                        s.print.ink_volume[ch] = v.round() as i32
                    }
                },
            )
            .step(5.0)
            .unit("%")
            .bipolar()
            .default(0.0)
            .swatch(c(hex))
            .shown(ink_adjust(v))
            .help(format!(
                "Raise or lower {} ink (±0% = as the profile prints)",
                name.to_lowercase()
            ))
            .build(s, k),
        );
    }
    let dot_max_default = PROFILE_DOT_MAX * 100.0;
    // Ink use per channel is read in the Preview panel (one ink readout).
    // Drop sizes moved to Output › Quality (one control).
    body.child(
        SliderRow::new(
            "dotmax",
            "Ink cap",
            s.print.dot_max * 100.0,
            30.0..=100.0,
            |s: &mut State, v, done| {
                if done {
                    s.set_print(|p| p.dot_max = v / 100.0)
                } else {
                    s.print.dot_max = v / 100.0
                }
            },
        )
        .step(5.0)
        .unit("%")
        .default(dot_max_default)
        .help(
            "Ink cap per channel. The printer profile (built in, or the loaded \
             package) already limits the ink, so 100% is the default.",
        )
        .build(s, k),
    )
}

/// "0.11 mm" for an inflation in 720 dpi pixels ("" at zero).
fn inflation_text(px: i32) -> String {
    let mm = px.unsigned_abs() as f32 * 25.4 / 720.0;
    if px == 0 {
        String::new()
    } else {
        format!("{mm:.2} mm")
    }
}

fn white(s: &State, k: &Kit, layer: &mut Vec<El>) -> El {
    let print_white = view_kit::switch_row(
        k,
        "white-on",
        "Print white underbase",
        s.print.white_off.then_some(
            "No white ink: colors print straight onto the film (white and light garments).",
        ),
        !s.print.white_off,
        |s: &mut State| s.set_print(|p| p.white_off = !p.white_off),
    );
    if s.print.white_off {
        return view_kit::rows().child(print_white);
    }
    let mode = s.white_mode();
    let spot_item = s.item().and_then(|it| it.spot.as_ref());
    let any_spot = s.items.iter().any(|it| it.spot.is_some());
    let opts: Vec<view_kit::Opt> = WHITE_MODES
        .iter()
        .zip(WHITE_MODE_HINTS)
        .map(|(n, h)| view_kit::Opt::new(*n, Some(h)))
        .collect();
    let mut body = view_kit::rows()
        .child(print_white)
        .child(view_kit::select_row(
            s,
            k,
            layer,
            "white-mode",
            "White mode",
            &opts,
            s.print.white_mode,
            |s: &mut State, i, _: &mut Tx| {
                s.set_print(|p| p.white_mode = i);
                s.message = None;
            },
        ));
    // Spot channel notes: what this item has, and whether it's used.
    let spot_note = match (mode == WhiteMode::SpotChannel, spot_item) {
        (true, Some(sp)) => Some(format!(
            "Spot white channel “{}” found: it is the white.",
            sp.name
        )),
        (true, None) if s.item().is_some() => Some("No spot white channel: no white".into()),
        (true, None) => (!any_spot).then(|| "No artwork has a spot white channel".into()),
        (false, Some(sp)) => Some(format!("Spot white “{}” unused in this mode", sp.name)),
        (false, None) => None,
    };
    if let Some(n) = spot_note {
        body = body.child(view_kit::row_note(n));
    }
    if mode == WhiteMode::SpotChannel {
        body = body.child(view_kit::switch_row(
            k,
            "spot-invert",
            "Invert spot channel",
            Some("Dark = white"),
            s.print.spot_invert,
            |s: &mut State| s.set_print(|p| p.spot_invert = !p.spot_invert),
        ));
    }
    let mut edges = row()
        .w_full()
        .center_y()
        .child(view_kit::group_label("Edges"));
    if s.printer_tools() {
        // Find the inflation with one strip (Settings › Calibration has it too).
        edges = edges.child(el().grow(1.0)).child(
            rune_kit::Link::new("Print test…")
                .on_press(|s: &mut State| s.request_choke_test())
                .build(k)
                .key("white-choke-test"),
        );
    }
    body = body.child(edges).child(
        // ±180 px at 720 dpi = ±0.25 in, the manual's recommended maximum.
        SliderRow::new(
            "inflation",
            "Inflation",
            s.print.inflate_px as f32,
            -180.0..=180.0,
            |s: &mut State, v, done| {
                if done {
                    s.set_print(|p| p.inflate_px = v.round() as i32)
                } else {
                    s.print.inflate_px = v.round() as i32
                }
            },
        )
        .step(1.0)
        .unit("px")
        .bipolar()
        .default(0.0)
        .help("White inflation: choke (inside the color) to spread (outside)")
        .ends("Choke", inflation_text(s.print.inflate_px), "Spread")
        .build(s, k),
    );
    if mode.uses_dark_reduce() {
        body = body.child(
            SliderRow::new(
                "dark-white",
                "Less white under darks",
                s.print.dark_reduce * 100.0,
                0.0..=100.0,
                |s: &mut State, v, done| {
                    if done {
                        s.set_print(|p| p.dark_reduce = v / 100.0)
                    } else {
                        s.print.dark_reduce = v / 100.0
                    }
                },
            )
            .step(5.0)
            .unit("%")
            .stacked()
            .shown(if s.print.dark_reduce > 0.0 {
                format!("{:.0}%", s.print.dark_reduce * 100.0)
            } else {
                "Off".into()
            })
            .default(0.0)
            .help("Off prints full white. Higher takes white away under dark colors, so a dark shirt shows through.")
            .build(s, k),
        );
        if s.print.dark_reduce > 0.0 {
            let knock_default = crate::Print::default().black_knockout * 100.0;
            body = body.child(
                SliderRow::new(
                    "black-knockout",
                    "Knockout",
                    s.print.black_knockout * 100.0,
                    0.0..=40.0,
                    |s: &mut State, v, done| {
                        if done {
                            s.set_print(|p| p.black_knockout = v / 100.0)
                        } else {
                            s.print.black_knockout = v / 100.0
                        }
                    },
                )
                .step(1.0)
                .unit("%")
                .shown(if s.print.black_knockout > 0.0 {
                    format!("≤ {:.0}%", s.print.black_knockout * 100.0)
                } else {
                    "Off".into()
                })
                .default(knock_default)
                .help(
                    "Black knockout: colors this dark get no white at all, so a dark shirt \
                     shows through. Off keeps the reduced white under black too.",
                )
                .build(s, k),
            );
        }
    }
    body = white_screen_rows(s, k, body);
    let dbl = s.print.white_volume == WhiteVolume::Double;
    body.child(view_kit::group_label("Ink"))
        .child(view_kit::segmented_row(
            "White volume",
            view_kit::Segmented::new(
                "white-volume",
                &["Normal", "Double"],
                Some(dbl as usize),
                |s: &mut State, i| {
                    s.set_print(|p| {
                        p.white_volume = if i == 1 {
                            WhiteVolume::Double
                        } else {
                            WhiteVolume::Normal
                        }
                    })
                },
            )
            .help(1, "Every white pixel twice, finer weave: ≈ 2.5× the passes"),
        ))
        .child(view_kit::info_row(
            "White coverage",
            s.item()
                .and_then(|it| it.preview.as_ref())
                .map(|p| format!("{:.0}%", p.coverage[4]))
                .unwrap_or_default(),
        ))
}

/// Change the sheet's halftoned white: live while a slider moves (the
/// previews re-render on release).
fn set_white_screen(
    s: &mut State,
    done: bool,
    f: impl FnOnce(&mut opendtf_rip::underbase::WhiteScreen),
) {
    let apply = |p: &mut crate::Print| {
        if let Some(w) = &mut p.white_screen {
            f(w);
        }
    };
    if done {
        s.set_print(apply);
    } else {
        apply(&mut s.print);
    }
}

/// "Halftone white": under solid color only part of the area gets white,
/// as dots, for lighter and softer large prints.
fn white_screen_rows(s: &State, k: &Kit, body: El) -> El {
    use opendtf_rip::underbase::{WhiteScreen, WhiteShape};
    let ws = s.print.white_screen;
    let mut body = body
        .child(view_kit::group_label("Halftone"))
        .child(view_kit::switch_row(
            k,
            "white-screen",
            "Halftone white",
            Some("Dots of white under solid color: lighter, softer large prints, less white ink"),
            ws.is_some(),
            |s: &mut State| {
                s.set_print(|p| {
                    p.white_screen = match p.white_screen {
                        Some(_) => None,
                        None => Some(WhiteScreen::default()),
                    }
                })
            },
        ));
    let Some(ws) = ws else { return body };
    let d = WhiteScreen::default();
    body = body
        .child(
            SliderRow::new(
                "white-coverage",
                "Coverage",
                ws.coverage * 100.0,
                10.0..=100.0,
                |s: &mut State, v, done| set_white_screen(s, done, |w| w.coverage = v / 100.0),
            )
            .step(5.0)
            .unit("%")
            .default(d.coverage * 100.0)
            .help("Share of the area under solid color that gets white")
            .build(s, k),
        )
        .child(view_kit::segmented_row(
            "Screen",
            view_kit::Segmented::new(
                "white-shape",
                &["Dots", "Lines", "Grid", "FM"],
                WhiteShape::ALL.iter().position(|x| *x == ws.shape),
                |s: &mut State, i| {
                    set_white_screen(s, true, |w| w.shape = WhiteShape::ALL[i.min(3)])
                },
            )
            .help(3, "FM (error diffusion): fine scattered dots"),
        ));
    if ws.shape != WhiteShape::Fm {
        body = body
            .child(
                SliderRow::new(
                    "white-lpi",
                    "Frequency",
                    ws.lpi,
                    20.0..=85.0,
                    |s: &mut State, v, done| set_white_screen(s, done, |w| w.lpi = v),
                )
                .step(1.0)
                .unit("lpi")
                .default(d.lpi)
                .help("Lines per inch on the film")
                .build(s, k),
            )
            .child(
                SliderRow::new(
                    "white-angle",
                    "Angle",
                    ws.angle_deg,
                    0.0..=90.0,
                    |s: &mut State, v, done| set_white_screen(s, done, |w| w.angle_deg = v),
                )
                .step(0.5)
                .unit("°")
                .default(d.angle_deg)
                .build(s, k),
            );
    }
    body.child(
        SliderRow::new(
            "white-edge",
            "Solid edge",
            ws.solid_edge_px as f32,
            0.0..=24.0,
            |s: &mut State, v, done| {
                set_white_screen(s, done, |w| w.solid_edge_px = v.round() as u32)
            },
        )
        .step(1.0)
        .unit("px")
        .default(d.solid_edge_px as f32)
        .help("A solid white rim at the design's edge (720 dpi pixels), so outlines stay crisp")
        .build(s, k),
    )
}

/// Printer profile: a vendor package (.pmm) or a CMYK output .icc.
fn printer_profile_dialog(tx: &mut Tx) {
    let options = FileDialogOptions {
        title: "Load printer profile".into(),
        filters: vec![(
            "Profile package or ICC".into(),
            ["pmm", "icc", "icm"].map(String::from).to_vec(),
        )],
        ..Default::default()
    };
    tx.open_files(options, |s: &mut State, result, _| match result {
        Ok(Some(files)) => {
            if let Some(f) = files.into_iter().next() {
                let mut ok = false;
                s.set_color(|c| {
                    ok = c.load_printer(&f);
                    // Like Colorbox: the package's own reference chain
                    // (e.g. ISO Coated v2, Perceptual) when it is installed.
                    if ok {
                        let dirs = c.reference_dirs();
                        c.auto_reference(&dirs);
                    }
                });
                // The profile's own curves and ink limits do the job the
                // built-in 60% cap does, so it prints at full scale (a 60% cap
                // on top printed washed out; 100% matched the art, 2026-12-19).
                if ok {
                    s.set_print(|p| p.dot_max = PROFILE_DOT_MAX);
                }
            }
        }
        Ok(None) => {}
        Err(e) => s.message = Some(format!("Open dialog failed: {e}")),
    });
}

/// Source profile from a file (an RGB .icc).
fn source_profile_dialog(tx: &mut Tx) {
    let options = FileDialogOptions {
        title: "Source RGB profile".into(),
        filters: vec![(
            "ICC profiles".into(),
            ["icc", "icm"].map(String::from).to_vec(),
        )],
        ..Default::default()
    };
    tx.open_files(options, |s: &mut State, result, _| match result {
        Ok(Some(files)) => {
            if let Some(f) = files.into_iter().next() {
                s.set_color(|c| {
                    c.load_source(&f);
                });
            }
        }
        Ok(None) => {}
        Err(e) => s.message = Some(format!("Open dialog failed: {e}")),
    });
}

/// The CMYK reference profile for the reference chain (an .icc such as
/// ISOcoated_v2_eci.icc).
/// A note under the reference rows only when something needs attention: no
/// reference yet, or one the package's device link wasn't made for (then the
/// conversion goes through the printer profile instead).
fn reference_note(cm: &crate::color::ColorSettings) -> Option<String> {
    let link = cm.printer.as_ref()?.device_link.as_ref();
    match (&cm.reference, link) {
        (None, _) => Some(
            "Choose the reference profile; until then the printer profile is used directly.".into(),
        ),
        (Some(r), Some(l)) if !l.accepts(r) => cm.route_note(),
        _ => None,
    }
}

fn reference_profile_dialog(tx: &mut Tx) {
    let options = FileDialogOptions {
        title: "Reference CMYK profile".into(),
        filters: vec![(
            "ICC profiles".into(),
            ["icc", "icm"].map(String::from).to_vec(),
        )],
        ..Default::default()
    };
    tx.open_files(options, |s: &mut State, result, _| match result {
        Ok(Some(files)) => {
            if let Some(f) = files.into_iter().next() {
                s.set_color(|c| {
                    c.load_reference(&f);
                });
            }
        }
        Ok(None) => {}
        Err(e) => s.message = Some(format!("Open dialog failed: {e}")),
    });
}

/// The Print dialog's Speed row: one of the three, or for a one-speed
/// printer the move it actually uses (its profile names it).
pub fn speed_text(
    model: opendtf_protocol::model::PrinterModel,
    speed: opendtf_protocol::pass::PrintSpeed,
) -> String {
    if model.has_speeds() {
        speed.label().to_string()
    } else {
        model.printer().motion_text.clone()
    }
}

fn color(s: &State, k: &Kit, layer: &mut Vec<El>) -> El {
    let cm = &s.color;
    let managed = cm.printer.is_some();
    let small = |t: &str| {
        Button::new(t.to_string())
            .variant(ButtonVariant::Ghost)
            .control_size(rune_kit::ControlSize::Small)
    };
    let printer = row()
        .w_full()
        .min_h(view_kit::ROW_H)
        .gap(view_kit::COL_GAP)
        .center_y()
        .child(view_kit::label_col("Printer"))
        .child(
            view_kit::value(cm.printer_name(s.color_builtin()))
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .wrap()
                .help(if managed {
                    "The loaded printer profile package".to_string()
                } else {
                    match s.color_builtin() {
                        opendtf_protocol::printers::ColorBuiltin::M1630Pro => {
                            "OpenDTF's built-in M1630 Pro profile, fitted to the printer's own \
                             profile package (about 1 ΔE from it on average), ink limits \
                             included. Load the package (.pmm) to use it exactly."
                        }
                        opendtf_protocol::printers::ColorBuiltin::M1630Original => {
                            "OpenDTF's built-in M1630 profile, fitted to the M1630's Colorbox \
                             equipment profile and the M1630 Pro's measured 720 × 1080 \
                             calibration, ink limits included. Load a profile to use your own."
                        }
                        opendtf_protocol::printers::ColorBuiltin::M1630ProSml1080 => {
                            "OpenDTF's built-in M1630 Pro profile for 720 × 1080 with three drop \
                             sizes, fitted to the printer's own SML profile package, ink limits \
                             included. Load the package (.pmm) to use it exactly."
                        }
                        opendtf_protocol::printers::ColorBuiltin::M1630Pro1080 => {
                            "OpenDTF's built-in M1630 Pro profile for 720 × 1080, fitted to the \
                             printer's own 720 × 1080 profile package (about 1 ΔE from it on \
                             average), ink limits included. Load the package (.pmm) to use it \
                             exactly."
                        }
                    }
                    .to_string()
                }),
        );
    // The buttons on their own row, under the name: the name gets the whole
    // width ("Built-in M1630 Pro profile" on one line).
    let load = small("Load…")
        .help(
            "Load the printer's profile package (.pmm) or a CMYK output profile (.icc)".to_string(),
        )
        .on_press(|_: &mut State, tx: &mut Tx| printer_profile_dialog(tx))
        .build(k)
        .key("printer-load");
    let mut buttons = row()
        .w_full()
        .gap(view_kit::COL_GAP)
        .child(el().w(view_kit::LABEL_W))
        .child(load);
    if managed {
        buttons = buttons.child(
            small("Use built-in profile")
                .on_press(|s: &mut State| {
                    s.set_color(|c| {
                        c.printer = None;
                    });
                    s.set_print(|p| p.dot_max = crate::Print::default().dot_max);
                })
                .build(k),
        );
    }
    let pure = s.print.pure_colors;
    let pure_row = view_kit::rows()
        .gap(2.0)
        .child(view_kit::switch_row(
            k,
            "pure-colors",
            "Pure colors",
            Some(
                "Print exact pure cyan, magenta, yellow and black as solid single inks at full \
                 strength — for test sheets and flat logos. Red, green and blue print as two \
                 solid inks. Everything else goes through the profile. Applies to the whole \
                 sheet.",
            ),
            pure,
            |s: &mut State| {
                let on = !s.print.pure_colors;
                s.set_pure_colors(on);
            },
        ))
        .child(
            text(if pure {
                "Pure C, M, Y, K, R, G, B print as solid ink"
            } else {
                "Through the color profile, like all colors"
            })
            .font(view_kit::CAPTION)
            .color(muted())
            .w_full()
            .wrap()
            .key("pure-colors-line"),
        );
    let mut body = view_kit::rows()
        .child(printer)
        .child(buttons)
        .child(pure_row);
    if let Some(e) = &cm.error {
        body = body.child(
            text(e.clone())
                .font(view_kit::CAPTION)
                .color(c(0xff8a7a))
                .w_full()
                .wrap(),
        );
    }
    if !managed {
        return body;
    }

    let source_opts: Vec<view_kit::Opt> = crate::color::SOURCES
        .iter()
        .enumerate()
        .map(|(i, n)| match (&cm.source, i) {
            (opendtf_rip::color::SourceProfile::File(p), 4) => {
                view_kit::Opt::new(format!("File: {}", p.name), Some("Choose another .icc"))
            }
            (_, 0) => view_kit::Opt::new(*n, Some("The artwork's profile, else sRGB")),
            (_, 4) => view_kit::Opt::new(*n, Some("An RGB .icc from disk")),
            _ => view_kit::Opt::new(*n, None),
        })
        .collect();
    let intent_opts: Vec<view_kit::Opt> = Intent::ALL
        .iter()
        .map(|i| {
            view_kit::Opt::new(
                i.name(),
                Some(match i {
                    Intent::Perceptual => "Smooth whole-gamut fit · photos",
                    Intent::RelativeColorimetric => "Exact in gamut, clips the rest · logos",
                    Intent::Saturation => "Vivid over accurate · graphics",
                    Intent::AbsoluteColorimetric => "Exact, incl. media white · proofing",
                }),
            )
        })
        .collect();
    let cur_intent = Intent::ALL
        .iter()
        .position(|i| *i == cm.intent)
        .unwrap_or(0);
    let cal = cm.printer.as_ref().and_then(|p| p.calibration.as_ref());
    let chain_opts = [
        view_kit::Opt::new(
            "Reference",
            Some("Recommended · through the reference profile and the package's device link"),
        ),
        view_kit::Opt::new(
            "Printer profile only",
            Some("Straight to the printer profile"),
        ),
    ];
    body = body.child(view_kit::select_row(
        s,
        k,
        layer,
        "color-chain",
        "Conversion",
        &chain_opts,
        usize::from(!cm.use_reference),
        |s: &mut State, i, _: &mut Tx| s.set_color(|c| c.use_reference = i == 0),
    ));
    if cm.use_reference {
        let shown = cm.reference.as_ref().map_or_else(
            || {
                cm.wanted_reference().map_or_else(
                    || "None chosen".to_string(),
                    |w| format!("Not found · install or choose {w}"),
                )
            },
            |r| {
                r.path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| r.icc.name.clone())
            },
        );
        let reference = row()
            .w_full()
            .min_h(view_kit::ROW_H)
            .gap(view_kit::COL_GAP)
            .center_y()
            .child(view_kit::label_col("Reference"))
            .child(
                view_kit::value(shown)
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0)
                    .wrap(),
            )
            .child(
                small("Choose…")
                    .help(
                        "Choose the CMYK reference profile, e.g. ISOcoated_v2_eci.icc (ISO Coated v2, ECI)"
                            .to_string(),
                    )
                    .on_press(|_: &mut State, tx: &mut Tx| reference_profile_dialog(tx))
                    .build(k)
                    .key("reference-choose"),
            );
        let variant_opts: Vec<view_kit::Opt> = crate::color::VARIANTS
            .iter()
            .map(|i| {
                view_kit::Opt::new(
                    i.name(),
                    Some(match i {
                        Intent::Perceptual => "Default · smooth whole-gamut fit",
                        Intent::RelativeColorimetric => {
                            "Exact in the reference gamut, clips the rest"
                        }
                        _ => "Vivid over accurate · graphics",
                    }),
                )
            })
            .collect();
        body = body
            .child(reference)
            .child(view_kit::select_row(
                s,
                k,
                layer,
                "color-variant",
                "Variant",
                &variant_opts,
                cm.variant_index(),
                |s: &mut State, i, _: &mut Tx| {
                    let v = crate::color::VARIANTS[i];
                    s.set_color(|c| c.variant = v);
                },
            ))
            .children(reference_note(cm).map(view_kit::row_note));
    }
    body = body.child(view_kit::select_row(
        s,
        k,
        layer,
        "color-source",
        "Source",
        &source_opts,
        cm.source_index(),
        |s: &mut State, i, tx: &mut Tx| {
            if i == 4 {
                source_profile_dialog(tx);
            } else {
                s.set_color(|c| c.set_source_index(i));
            }
        },
    ));
    // The reference chain uses its variant instead.
    if !cm.use_reference {
        body = body.child(view_kit::select_row(
            s,
            k,
            layer,
            "color-intent",
            "Intent",
            &intent_opts,
            cur_intent,
            |s: &mut State, i, _: &mut Tx| {
                let i = Intent::ALL[i];
                s.set_color(|c| c.intent = i);
            },
        ));
    }
    body = body.child(view_kit::switch_row(
        k,
        "bpc",
        "Black point compensation",
        None,
        cm.bpc,
        |s: &mut State| s.set_color(|c| c.bpc = !c.bpc),
    ));
    if let Some(cal) = cal {
        body = body
            .child(view_kit::switch_row(
                k,
                "calibration",
                "Calibration curves",
                None,
                cm.calibration,
                |s: &mut State| s.set_color(|c| c.calibration = !c.calibration),
            ))
            .child(view_kit::switch_row(
                k,
                "ink-limit",
                &match cal.total_ink_limit {
                    Some(l) => format!("Total ink limit {l:.0}%"),
                    None => "Total ink limit".into(),
                },
                None,
                cm.ink_limit,
                |s: &mut State| s.set_color(|c| c.ink_limit = !c.ink_limit),
            ));
        if let Some(m) = &cal.mode {
            body = body.child(view_kit::info_row("Calibrated for", m.clone()));
        }
    } else {
        body = body.child(view_kit::info_row("Calibration", "None (bare .icc)"));
    }
    body
}

fn output(s: &State, k: &Kit, layer: &mut Vec<El>) -> El {
    let dbl = s.print.white_volume == WhiteVolume::Double && !s.print.white_off;
    view_kit::rows()
        .child(view_kit::control_row(
            "Preset",
            crate::view_project::preset_menu(s, k, layer),
        ))
        // ── Transfer
        .child(view_kit::group_label("Transfer"))
        .child(view_kit::switch_row(
            k,
            "mirror",
            "Mirror for transfer",
            Some(if s.print.mirror {
                "Reads right on the shirt"
            } else {
                "Prints exactly as on screen"
            }),
            s.print.mirror,
            |s: &mut State| s.set_print(|p| p.mirror = !p.mirror),
        ))
        // (The print start is the printer's: Settings › Printers ›
        // Calibration › Print start from home.)
        // ── Quality
        .child(view_kit::group_label("Quality"))
        .children(resolution_row(s))
        .children(drop_sizes_row(s))
        .child(view_kit::segmented_row(
            "Feather",
            view_kit::Segmented::new(
                "feather",
                &["Standard", "Fine"],
                Some((dbl || s.print.feather == WeaveStep::Fine) as usize),
                |s: &mut State, i| {
                    s.set_print(|p| {
                        p.feather = if i == 1 {
                            WeaveStep::Fine
                        } else {
                            WeaveStep::Standard
                        }
                    })
                },
            )
            .help(
                0,
                if dbl {
                    "Double white always prints Fine"
                } else {
                    "Faster: 2–3 passes per row (Colorbox feather 70)"
                },
            )
            .help(
                1,
                "Smoother: more passes per row, ≈ 2.5× the passes (Colorbox feather 100)",
            ),
        ))
        .child(view_kit::segmented_row(
            "Direction",
            view_kit::Segmented::new(
                "direction",
                &["Both ways", "One way"],
                Some((s.print.direction == PrintDirection::Unidirectional) as usize),
                |s: &mut State, i| {
                    s.set_print(|p| {
                        p.direction = if i == 1 {
                            PrintDirection::Unidirectional
                        } else {
                            PrintDirection::Bidirectional
                        }
                    })
                },
            )
            .help(0, "Bidirectional: prints in both directions, fastest")
            .help(
                1,
                "Unidirectional: prints moving away from home only, ≈ 1.75× the time, tighter registration",
            ),
        ))
        .child(if s.printer_model().has_speeds() {
            view_kit::segmented_row(
                "Speed",
                view_kit::Segmented::new(
                    "speed",
                    &["High", "Medium", "Low"],
                    Some(s.print.speed as usize),
                    |s: &mut State, i| {
                        s.set_print(|p| p.speed = PrintSpeed::ALL[i.min(2)])
                    },
                )
                .help(0, "Fastest (Colorbox High)")
                .help(1, "Slower speeds print sharper fine detail and take longer: ≈ 1.35× per pass")
                .help(2, "Slower speeds print sharper fine detail and take longer: ≈ 2× per pass"),
            )
        } else {
            view_kit::info_row("Speed", "One speed on the M1630 (alpha)").key("speed-one")
        })
        // ── Finishing
        .child(view_kit::group_label("Finishing"))
        .child(if s.printer_model().has_cutter() {
            view_kit::switch_row(
                k,
                "auto-cut",
                "Automatic cutter",
                Some("After the job: feed 100 mm, cut, back 60 mm"),
                s.print.auto_cut,
                |s: &mut State| s.set_print(|p| p.auto_cut = !p.auto_cut),
            )
        } else {
            view_kit::info_row("Automatic cutter", "Not on the M1630 yet: cut by hand")
                .key("auto-cut-none")
        })
        // ── Job
        .child(view_kit::group_label("Job"))
        .child(view_kit::info_row("Resolution", "720 × 1440 dpi"))
        .child(view_kit::info_row(
            "Inks",
            match s.drops() {
                crate::Drops::Three => "K C M Y W · 3 drop sizes",
                crate::Drops::Two => "K C M Y W · 2 drop sizes",
                crate::Drops::SmallOnly => "K C M Y small · W 2 sizes",
            },
        ))
        .child(view_kit::info_row(
            "Job size",
            format!("{:.1} MB", s.sheet_job_bytes() as f64 / 1e6),
        ))
        // ── Project
        .child(view_kit::group_label("Project"))
        .child(crate::view_project::embed_switch(s, k))
}

/// The right panel: the editing tool's controls while one is active,
/// otherwise the print settings (overview).
fn inspector(s: &State, k: &Kit, layer: &mut Vec<El>) -> El {
    if s.tool.edits() {
        return view_edit::edit_panel(s, k, layer);
    }
    let vol_total: i32 = s.print.ink_volume.iter().sum::<i32>() / 4;
    let tools = s.printer_tools();
    col()
        .key("inspector")
        .w(320.0)
        .h_full()
        .fill(bg_panel())
        .border_sides([0.0, 0.0, 0.0, 1.0], line())
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(crate::view_preview::preview_panel(s, k, layer))
        .child(section(0, s, arrange(s, k, layer), None))
        // Design only: Ink volume, White, Color and Output only change how
        // the M1630 Pro prints (export and proofs take the designs as
        // edited), so they're hidden. Embed images stays in the File menu.
        .children(tools.then(|| {
            section(
                1,
                s,
                ink_volume(s, k),
                Some(if s.print.ink_volume.iter().all(|&v| v == 0) {
                    "Default".to_string()
                } else {
                    format!("Total {}", ink_adjust(vol_total))
                }),
            )
        }))
        .children(tools.then(|| section(2, s, white(s, k, layer), None)))
        .children(tools.then(|| {
            section(
                3,
                s,
                color(s, k, layer),
                s.print.pure_colors.then(|| "Pure colors".to_string()),
            )
        }))
        .children(tools.then(|| section(4, s, output(s, k, layer), Some(s.preset_label()))))
        .child(section(
            5,
            s,
            view_edit::media_section(s, k, layer),
            Some(s.media.describe()),
        ))
}

// ── status bar & root ─────────────────────────────────────────────────

/// Scheduled maintenance in the status bar: the heads-up's countdown with
/// Skip this time and Run now, or the running step with Stop.
fn sched_chip(s: &State, k: &Kit) -> Option<El> {
    let (line, running) = s.sched_status()?;
    let small = |t: &str, key: &str, accent: bool, f: fn(&mut State)| {
        Button::new(t.to_string())
            .variant(if accent {
                ButtonVariant::Submit
            } else {
                ButtonVariant::Outline
            })
            .control_size(rune_kit::ControlSize::Small)
            .on_press(f)
            .build(k)
            .key(key.to_string())
    };
    let mut r = row().key("status-sched").gap(8.0).center_y().child(
        text(line)
            .role("status")
            .font(type_::LABEL)
            .color(txt())
            .max_lines(1)
            .shrink(),
    );
    if running {
        r = r.child(small("Stop", "sched-stop", false, |s| s.sched_stop()));
    } else {
        r = r.child(small("Skip this time", "sched-skip", false, |s| {
            s.sched_skip()
        }));
        if matches!(s.sched, crate::schedule::Phase::HeadsUp { .. }) {
            r = r.child(small("Run now", "sched-run-now", true, |s| {
                s.sched_run_now()
            }));
        }
    }
    Some(r)
}

fn status_bar(s: &State, k: &Kit, layer: &mut Vec<El>) -> El {
    // Fixed zones (status_bar.rs): left the project and the printer, the
    // middle one thing at a time, right the notices, estimate, zoom, units.
    // Design only: no printer status, progress or queue.
    let tools = s.printer_tools();
    let narrow = s.bar_narrow();
    let printing = s.print_flow.printing();
    let maint = s.print_flow.maintaining();
    let manual = s.print_flow.manual();
    let activity = if let Some((op, p)) = maint {
        format!("{} {}% · {}", op.running(), p.percent(), p.last)
    } else if let (Some(op), PrintFlow::Manual { progress, .. }) = (manual, &s.print_flow) {
        format!("{} · {}", op.running(), progress.last)
    } else if let Some(p) = printing {
        match p.control.phase() {
            print::Phase::Pausing => format!(
                "Pausing after the current pass ({}/{})…",
                (p.done + 1).min(p.total),
                p.total
            ),
            print::Phase::Paused => format!(
                "Paused after pass {}/{} · carriage at rest, head uncapped (capped after 1 min)",
                p.done, p.total
            ),
            print::Phase::PausedCapped => format!(
                "Paused after pass {}/{} · head parked and capped",
                p.done, p.total
            ),
            print::Phase::Resuming => format!("Resuming at pass {}/{}…", p.done + 1, p.total),
            print::Phase::Canceling => format!(
                "Canceling after pass {}/{}: pump off, head off, carriage home, capping…",
                p.done, p.total
            ),
            _ if narrow => format!("{}/{}", p.done, p.total),
            // The worker's pass lines are a log ("pass 37/100: -> 2944 cols, …").
            _ if p.last.starts_with("pass ") => {
                format!("Printing pass {} of {}", p.done.max(1), p.total)
            }
            _ => format!("Printing pass {}/{} · {}", p.done, p.total, p.last),
        }
    } else if let Link::Starting { percent } = s.link {
        format!("Starting printer… {percent}%")
    } else if matches!(s.print_flow, PrintFlow::Preparing) {
        "Preparing the print job…".to_string()
    } else if s.applying() {
        "Applying edits…".to_string()
    } else if s.rendering() {
        "Rendering previews…".to_string()
    } else {
        String::new()
    };
    let link = match (&s.usb, &s.link) {
        _ if printing.is_some() => s
            .print_flow
            .phase()
            .map_or("Printing", |p| p.label())
            .to_string(),
        _ if maint.is_some() => "Maintenance".to_string(),
        _ if manual.is_some() => "Moving".to_string(),
        (_, Link::Starting { .. }) => "Starting printer".to_string(),
        (Some(_), Link::Ready) if narrow => "Ready".to_string(),
        (Some(_), Link::Ready) => format!("{} · Ready", s.printer_name()),
        (Some(_), _) => format!("{} · USB 2.0", s.printer_name()),
        (None, _) => "No printer".to_string(),
    };
    let fraction = match (printing.or(maint.map(|m| m.1)), &s.link) {
        (Some(p), _) => Some(p.done as f32 / p.total.max(1) as f32),
        (None, Link::Starting { percent }) => Some(*percent as f32 / 100.0),
        _ => None,
    };
    let progress = fraction.filter(|_| tools).map(|f| {
        let k = Kit::neutral(crate::theme::dark());
        Progress::new(Some(f)).build(&k).w(160.0)
    });
    // The middle, by priority: a print, a scheduled run or heads-up (with
    // its buttons), a maintenance run or a move, start-up and work in
    // progress, then a new message for a few seconds.
    let sched = if printing.is_some() {
        None
    } else {
        sched_chip(s, k).filter(|_| tools)
    };
    let middle = if let Some(sc) = sched {
        sc
    } else if !activity.is_empty() {
        text(activity)
            .role("status")
            .font(type_::LABEL)
            .color(txt())
            .max_lines(1)
            .shrink()
    } else {
        text(s.bar_message().unwrap_or("").to_string())
            .role("status")
            .font(type_::LABEL)
            .color(muted())
            .max_lines(1)
            .shrink()
    };
    let mut left = row()
        .key("status")
        .w_full()
        .h(34.0)
        .px(14.0)
        .gap(if narrow { 12.0 } else { 18.0 })
        .center_y()
        .fill(bg_panel())
        .border_sides([1.0, 0.0, 0.0, 0.0], line())
        .on_layout(|s: &mut State, r: [f32; 4]| s.bar_w = r[2])
        .child(crate::view_project::project_chip(s))
        .children(tools.then(vsep))
        .children(tools.then(|| {
            row()
                .key("status-printer")
                .gap(6.0)
                .center_y()
                .child(el().size(8.0, 8.0).radius(4.0).fill(c(link_chip(s).0)))
                .child(value(link))
        }))
        .children(tools.then(vsep))
        .child(
            row()
                .key("status-middle")
                .grow(1.0)
                .shrink()
                .gap(10.0)
                .center_y()
                .children(progress.map(|p| if narrow { p.w(90.0) } else { p }))
                .child(middle),
        );
    left = left.children(notice_chips(s, k, layer, narrow));
    left = left.children(message_log(s, k, layer));
    left.child(vsep())
        .child(crate::view_project::cost_chip(s, k, layer, narrow))
        .child(vsep())
        .child(zoom_controls(s, k, layer))
        .child(vsep())
        .child(
            SegmentedControl::new(&["in", "mm"], Some(!s.inch as usize))
                .help(0, "Show inches")
                .help(1, "Show millimeters")
                .on_pick(|s: &mut State, i, _| s.set_inch(i == 0))
                .segment_size(34.0, 20.0)
                .fit()
                .build(k)
                .key("units"),
        )
}

/// The notices: the most urgent (or the one picked) as its own chip, the
/// rest folded into "+N" (all of them in a narrow bar).
fn notice_chips(s: &State, k: &Kit, layer: &mut Vec<El>, narrow: bool) -> Vec<El> {
    use crate::status_bar::Notice;
    let all = s.notices();
    let open_now = |n: Notice| match n {
        Notice::Battery | Notice::Waste => false,
        Notice::Queue => s.jobs.ui.open,
        Notice::Update => s.update_open,
    };
    let first = if narrow {
        s.notice_pick.filter(|p| all.contains(p) && open_now(*p))
    } else {
        s.first_notice(&all)
    };
    let mut out = Vec::new();
    if let Some(n) = first {
        out.extend(match n {
            Notice::Battery => Some(battery_chip(s)),
            Notice::Waste => Some(waste_chip(s)),
            Notice::Queue => crate::view_queue::chip(s),
            Notice::Update => crate::view_update::status_chip(s, k, layer),
        });
    }
    let rest: Vec<Notice> = all.into_iter().filter(|n| Some(*n) != first).collect();
    if rest.is_empty() {
        return out;
    }
    let words = |n: Notice| -> (String, u32) {
        match n {
            Notice::Battery => (battery_words(s), 0xe5b94e),
            Notice::Waste => (waste_words(s), 0xe5b94e),
            Notice::Queue => crate::view_queue::chip_text(s)
                .map_or((String::new(), 0x5aa9ff), |(t, _, ink)| (t, ink)),
            Notice::Update => (
                if let Some(r) = s.update_ready() {
                    format!("OpenDTF {} is ready to install", r.release.shown())
                } else if let Some(r) = s.update_notice() {
                    format!("Update available: OpenDTF {}", r.shown())
                } else {
                    String::new()
                },
                0x4cc38a,
            ),
        }
    };
    let n = rest.len();
    let trigger = row()
        .key("notices-chip")
        .role("button")
        .label(format!(
            "{n} more {}",
            if n == 1 { "notice" } else { "notices" }
        ))
        .focusable(true)
        .h(22.0)
        .px(9.0)
        .gap(5.0)
        .radius(6.0)
        .center_y()
        .fill(c(if s.notices_open { 0x23304a } else { 0x262b35 }))
        .hover(c(0x2f3540))
        .cursor(Cursor::Pointer)
        .child(
            text(if narrow {
                format!("{n}")
            } else {
                format!("+{n}")
            })
            .font(type_::LABEL)
            .color(txt()),
        )
        .child(rune::icon(&icons::CHEVRON_UP, 10.0).color(muted()))
        .on_press(|s: &mut State| s.notices_open = !s.notices_open);
    let mut list = col()
        .w_full()
        .gap(4.0)
        .padding(8.0)
        .child(label(format!("NOTICES · {n}")).px(4.0).py(2.0));
    for (i, notice) in rest.into_iter().enumerate() {
        let (t, ink) = words(notice);
        list = list.child(
            row()
                .key(format!("notice-{i}"))
                .role("menuitem")
                .label(t.clone())
                .focusable(true)
                .w_full()
                .px(8.0)
                .py(7.0)
                .gap(10.0)
                .radius(7.0)
                .center_y()
                .hover(c(0x262b35))
                .cursor(Cursor::Pointer)
                .child(el().size(8.0, 8.0).radius(4.0).fill(c(ink)))
                .child(text(t).font(type_::LABEL).color(txt()).shrink())
                .on_press(move |s: &mut State| s.open_notice(notice)),
        );
    }
    out.push(
        Popover::new("notices-menu")
            .trigger(trigger)
            .placement(Placement::TopEnd)
            .width(330.0)
            .child(list)
            .open(s.notices_open)
            .on_close(|s: &mut State| s.notices_open = false)
            .build(k, layer),
    );
    out
}

/// "Waste bottle ≈ 85 % full".
fn waste_words(s: &State) -> String {
    let f = s.prefs.prefs.waste.fraction().unwrap_or(0.0);
    format!("Waste bottle ≈ {:.0} % full", f * 100.0)
}

/// The waste bottle notice as a chip: opens Settings › Maintenance.
fn waste_chip(s: &State) -> El {
    let t = waste_words(s);
    row()
        .key("waste-chip")
        .role("button")
        .label(t.clone())
        .focusable(true)
        .h(22.0)
        .px(10.0)
        .gap(6.0)
        .radius(6.0)
        .center_y()
        .fill(c(0x3a3220))
        .hover(c(0x463c26))
        .cursor(Cursor::Pointer)
        .help(
            "Empty the waste ink bottle, then choose I emptied the waste bottle… (Printer menu \
             or Settings › Maintenance). Scheduled runs that would overfill it are paused \
             until then."
                .to_string(),
        )
        .child(rune::icon(&icons::DROP, 12.0).color(c(0xf3d68a)))
        .child(text(t).font(type_::LABEL).color(c(0xf3d68a)).max_lines(1))
        .on_press(|s: &mut State| s.open_notice(crate::status_bar::Notice::Waste))
}

/// "On battery: maintenance at 1:00 AM may not run".
fn battery_words(s: &State) -> String {
    match s.battery_warn {
        Some(at) => format!(
            "On battery: maintenance at {} may not run",
            crate::queue::clock(at * 1000)
        ),
        None => String::new(),
    }
}

/// The battery notice as a chip: opens Settings › Maintenance.
fn battery_chip(s: &State) -> El {
    let t = battery_words(s);
    row()
        .key("battery-chip")
        .role("button")
        .label(t.clone())
        .focusable(true)
        .h(22.0)
        .px(10.0)
        .gap(6.0)
        .radius(6.0)
        .center_y()
        .fill(c(0x3a3220))
        .hover(c(0x463c26))
        .cursor(Cursor::Pointer)
        .help(
            "This computer is on battery power and may go to sleep before the scheduled \
             maintenance. Plug it in to keep the schedule."
                .to_string(),
        )
        .child(rune::icon(&icons::WARN, 12.0).color(c(0xf3d68a)))
        .child(text(t).font(type_::LABEL).color(c(0xf3d68a)).max_lines(1))
        .on_press(|s: &mut State| s.open_notice(crate::status_bar::Notice::Battery))
}

/// The clock: the status bar's recent messages, newest first.
fn message_log(s: &State, k: &Kit, layer: &mut Vec<El>) -> Option<El> {
    if s.msg_log.is_empty() {
        return None;
    }
    let trigger = row()
        .key("msg-log-chip")
        .child(
            IconButton::new(&icons::CLOCK)
                .variant(rune_kit::IconButtonVariant::Ghost)
                .help("Recent messages".to_string())
                .size_px(24.0, 24.0)
                .pressed(s.msg_log_open)
                .on_press(|s: &mut State| {
                    s.msg_log_open = !s.msg_log_open;
                    s.msg_unread = false;
                })
                .build(k),
        )
        .children(
            (s.msg_unread && s.bar_message().is_none())
                .then(|| el().size(6.0, 6.0).radius(3.0).fill(c(0x5aa9ff))),
        );
    let mut list = col()
        .w_full()
        .gap(6.0)
        .padding(12.0)
        .child(label("RECENT MESSAGES"));
    for (ms, m) in s.msg_log.iter().rev().take(15) {
        list = list.child(
            row()
                .w_full()
                .gap(10.0)
                .child(label(crate::queue::clock(*ms)).w(64.0))
                .child(text(m.clone()).font(type_::LABEL).color(txt()).shrink()),
        );
    }
    Some(
        Popover::new("msg-log")
            .trigger(trigger)
            .placement(Placement::TopEnd)
            .width(420.0)
            .child(list)
            .open(s.msg_log_open)
            .on_close(|s: &mut State| s.msg_log_open = false)
            .build(k, layer),
    )
}

/// Status-bar zoom: −, the zoom % (type a value; the chevron opens Fit,
/// Fit selection and the common steps), +.
fn zoom_controls(s: &State, k: &Kit, layer: &mut Vec<El>) -> El {
    let pct = (s.zoom / ZOOM_100 * 100.0).round() as f64;
    let field = NumberField::new(&s.zoom_field)
        .label("Zoom")
        .suffix("%")
        .range(
            (crate::ZOOM_MIN / ZOOM_100 * 100.0) as f64
                ..=(crate::ZOOM_MAX / ZOOM_100 * 100.0) as f64,
        )
        .step(10.0)
        .decimals(0)
        .controlled_value(Some(pct))
        .on_edit(|s: &mut State| &mut s.zoom_field)
        .on_commit(|s: &mut State, v| s.set_zoom_pct(v))
        .build(k)
        // Room for "3200".
        .w(72.0)
        .key("zoom-field");
    let small = |ic: &'static Icon, help: &str, f: fn(&mut State)| {
        IconButton::new(ic)
            .variant(rune_kit::IconButtonVariant::Ghost)
            .help(help.to_string())
            .size_px(24.0, 24.0)
            .on_press(move |s: &mut State| f(s))
            .build(k)
    };
    let trigger = IconButton::new(&icons::CHEVRON)
        .variant(rune_kit::IconButtonVariant::Ghost)
        .help("Zoom presets".to_string())
        .size_px(20.0, 24.0)
        .pressed(s.zoom_menu)
        .on_press(|s: &mut State| s.zoom_menu = !s.zoom_menu)
        .build(k)
        .key("zoom-menu-trigger");
    let entry = |key: &'static str, name: &str, keys: &str, f: fn(&mut State)| {
        row()
            .key(key)
            .role("menuitem")
            .label(name.to_string())
            .focusable(true)
            .w_full()
            .px(10.0)
            .py(6.0)
            .radius(6.0)
            .center_y()
            .hover(c(0x23272f))
            .cursor(Cursor::Pointer)
            .child(value(name.to_string()).grow(1.0))
            .child(label(keys.to_string()))
            .on_press(move |s: &mut State| {
                s.zoom_menu = false;
                f(s)
            })
    };
    let menu = col()
        .w_full()
        .gap(1.0)
        .child(entry("zoom-menu-fit", "Fit sheet", "⌘0", |s| {
            s.zoom_fit()
        }))
        .child(entry("zoom-fit-sel", "Fit selection", "⌥⌘0", |s| {
            s.zoom_fit_selection()
        }))
        .child(el().w_full().h(1.0).fill(line()).my(4.0))
        .child(entry("zoom-50", "50 %", "", |s| s.set_zoom_pct(Some(50.0))))
        .child(entry("zoom-100", "100 %", "⌘1", |s| s.actual_size()))
        .child(entry("zoom-200", "200 %", "", |s| {
            s.set_zoom_pct(Some(200.0))
        }))
        .child(entry("zoom-400", "400 %", "", |s| {
            s.set_zoom_pct(Some(400.0))
        }))
        .child(entry("zoom-800", "800 %", "", |s| {
            s.set_zoom_pct(Some(800.0))
        }))
        .child(entry("zoom-1600", "1600 %", "", |s| {
            s.set_zoom_pct(Some(1600.0))
        }))
        .child(entry("zoom-3200", "3200 %", "", |s| {
            s.set_zoom_pct(Some(3200.0))
        }));
    let presets = Popover::new("zoom-menu")
        .trigger(trigger)
        .placement(Placement::TopEnd)
        .width(200.0)
        .child(menu)
        .open(s.zoom_menu)
        .on_close(|s: &mut State| s.zoom_menu = false)
        .build(k, layer);
    let fit = IconButton::new(&icons::FIT)
        .variant(rune_kit::IconButtonVariant::Ghost)
        .help("Fit the sheet (⌘0) · ⌥-click fits the selection (⌥⌘0)".to_string())
        .size_px(24.0, 24.0)
        .on_press(|s: &mut State, tx: &mut Tx| {
            if tx.mods().alt {
                s.zoom_fit_selection()
            } else {
                s.zoom_fit()
            }
        })
        .build(k)
        .key("zoom-fit");
    row()
        .key("zoom")
        .gap(2.0)
        .center_y()
        .child(fit)
        .child(el().w(4.0))
        .child(small(&icons::ZOOM_OUT, "Zoom out (⌘−)", |s| {
            s.zoom_by(1.0 / 1.25)
        }))
        .child(field)
        .child(presets)
        .child(small(&icons::ZOOM_IN, "Zoom in (⌘=)", |s| {
            s.zoom_by(1.25)
        }))
}

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    let dark = s.prefs.prefs.theme.is_dark(cx.system_dark());
    crate::theme::set_dark(dark);
    let mut k = Kit::neutral(dark);
    if !dark {
        // The kit's off-switch track is nearly white in light mode and
        // vanishes on light cards; give it a visible gray (only switches use it).
        k.c.layer_04 = Color::srgb(0xc3c8d0);
    }
    let mut layer = Vec::new();
    let menubar = view_edit::menu_bar(s, cx, &k, &mut layer);
    // With an in-window menu bar (Windows, Linux) that bar is the titlebar:
    // the window buttons sit at its right end, not over the toolbar below.
    let inset = if menubar.is_some() {
        cx.set_titlebar(rune::Titlebar::new(view_edit::MENU_H));
        0.0
    } else {
        // Put the macOS traffic lights in the toolbar's vertical middle, in
        // line with the OpenDTF logo (Electron's trafficLightPosition): the
        // close button's top-left, with the 14 pt buttons centered in the bar.
        cx.set_titlebar(
            rune::Titlebar::new(TOOLBAR_H).traffic_lights(16.0, (TOOLBAR_H - 14.0) / 2.0),
        );
        cx.titlebar_inset()
    };
    let body = col()
        .w_full()
        .h_full()
        .fill(bg_app())
        .children(menubar)
        .child(toolbar(s, &k, inset, &mut layer))
        .child(crate::view_options::options_bar(
            s,
            &k,
            &mut layer,
            cx.window_size().0,
        ))
        .children(startup_banner(s, &k))
        .children(far_guard_banner(s, &k))
        .children(waste_paused_banner(s, &k))
        .children(crate::view_queue::safety_banner(s, &k).filter(|_| s.printer_tools()))
        .children(banner(s, &k))
        .child(
            row()
                .w_full()
                .grow(1.0)
                .shrink()
                .min_h(0.0)
                .child(tool_rail(s, &k))
                .child(layers(s, &k))
                .child(canvas(s, &k))
                .child(if s.jobs.ui.open && s.printer_tools() {
                    crate::view_queue::panel(s, &k, &mut layer)
                } else {
                    inspector(s, &k, &mut layer)
                }),
        )
        .child(status_bar(s, &k, &mut layer))
        .on_drop_files(|s: &mut State, files: &[PathBuf], tx: &mut Tx| {
            s.drop_over = None;
            crate::open_files(s, files, tx)
        })
        .on_drop_hover(|s: &mut State, over: bool, tx: &mut Tx| {
            s.drop_over = over.then(|| tx.drag_paths().map_or(0, |p| p.len()));
        });
    print_dialog(s, &k, &mut layer);
    maint_dialog(s, &k, &mut layer);
    full_maint_dialog(s, &k, &mut layer);
    daily_dialog(s, &k, &mut layer);
    cancel_dialog(s, &k, &mut layer);
    view_edit::help_dialog(s, &k, &mut layer);
    crate::view_project::dialogs(s, &k, &mut layer);
    crate::view_prefs::dialog(s, &k, &mut layer);
    crate::view_prefs::sub_dialogs(s, &k, &mut layer);
    // Above Settings (Run now is on its Maintenance page).
    waste_run_dialog(s, &k, &mut layer);
    crate::view_gang::dialogs(s, &k, &mut layer);
    crate::view_shirt::order_dialog(s, &k, &mut layer);
    crate::view_lpi::dialog(s, &k, &mut layer);
    crate::view_export::dialog(s, &k, &mut layer);
    crate::view_proof::dialog(s, &k, &mut layer);
    crate::view_export::item_menu(s, &k, &mut layer);
    crate::view_queue::dialogs(s, &k, &mut layer);
    crate::view_printer_tools::welcome(s, &k, &mut layer);
    crate::view_update::whats_new(s, &k, &mut layer);
    crate::view_printer_tools::close_colorbox_dialog(s, &k, &mut layer);
    crate::view_usb_ports::new_port_dialog(s, &k, &mut layer);
    crate::view_waste::dialog(s, &k, &mut layer);
    crate::view_travel::dialog(s, &k, &mut layer);
    crate::view_align::dialog(s, &k, &mut layer);
    crate::view_choke::dialog(s, &k, &mut layer);
    crate::view_model::dialog(s, &k, &mut layer);
    crate::view_model::confirm_dialog(s, &k, &mut layer);
    // Key releases reach the root wherever focus is (Space ends the hand).
    rune_kit::root(body, layer)
        .on_key_up(|s: &mut State, ev: &rune::KeyEvent, _: &mut Tx| crate::keys::on_key_up(s, ev))
        // ⌘V while text is edited on the canvas pastes into it.
        .on_paste(|s: &mut State, t: &str, _: &mut Tx| {
            if s.text_editing.is_some() {
                s.text_key(crate::textedit::Edit::Insert(t.to_string()));
            }
        })
}

/// Output › Quality › Resolution: one choice per print mode the printer
/// offers (none with a single mode).
fn resolution_row(s: &State) -> Option<El> {
    let modes = s.print_modes();
    if modes.len() < 2 {
        return None;
    }
    let labels: Vec<&'static str> = modes.iter().map(|m| m.label()).collect();
    let at = modes
        .iter()
        .position(|m| *m == s.print_mode().with_drops(2));
    let mut seg = view_kit::Segmented::new("resolution", &labels, at, move |s: &mut State, i| {
        let modes = s.print_modes();
        if let Some(m) = modes.get(i) {
            s.set_resolution(m.dpi_y);
        }
    });
    for (i, m) in modes.iter().enumerate() {
        seg = seg.help(
            i,
            if m.dpi_y == 1080 {
                "720 × 1080 dpi, 6 passes: faster, less ink per area"
            } else {
                "720 × 1440 dpi, 8 passes: finer rows, more ink per area"
            },
        );
    }
    Some(view_kit::segmented_row("Resolution", seg))
}

/// The film the head can't print on, beside the sheet (the printable area):
/// the film guard on the home side (film edge → print start) and, when the
/// carriage can't reach the film's far edge, the rest of the film on the far
/// side. Dark and hatched (the film stays dark in both themes), with a line
/// at the printable edge, a vertical label where it fits and a tooltip;
/// nothing can be placed there.
fn film_strips(s: &State, o: [f32; 2]) -> Vec<El> {
    let z = s.zoom;
    let h = s.length_mm() * z;
    let mut out = Vec::new();
    // Only the part in view gets hatch tiles (the stage clips the rest).
    let vh = if s.view_size[1] > 0.0 {
        s.view_size[1]
    } else {
        h + o[1]
    };
    let strip = |key: &'static str, x: f32, w: f32, label: &str, edge_x: f32, tip: String| {
        let mut e = el()
            .key(key)
            .absolute(x, o[1])
            .size(w, h)
            .fill(c(0x1a1a1e))
            .clip_rounded(0.0)
            .help(tip)
            .help_delay(QUICK_TIP);
        let y0 = ((-o[1]) / HATCH_PT).floor().max(0.0) as usize;
        let y1 =
            (((vh - o[1]) / HATCH_PT).ceil().max(0.0) as usize).min((h / HATCH_PT).ceil() as usize);
        let cols = (w / HATCH_PT).ceil() as usize;
        for row in y0..y1 {
            for col in 0..cols {
                e = e.child(
                    el().absolute(col as f32 * HATCH_PT, row as f32 * HATCH_PT)
                        .size(HATCH_PT, HATCH_PT)
                        .pixels_fit(hatch(), rune::SurfaceFit::Stretch)
                        .inert(),
                );
            }
        }
        // The label, letter by letter down the strip, where it fits.
        if w >= 14.0 && !label.is_empty() && h > 16.0 * label.len() as f32 + 16.0 {
            let mut letters = col()
                .absolute((w - 10.0) / 2.0, 10.0 - o[1].min(0.0))
                .gap(0.0)
                .inert();
            for ch in label.chars() {
                letters = letters.child(
                    text(ch.to_string())
                        .font(crate::view_kit::CAPTION)
                        .color(Color::srgb(0xdadde2))
                        .w(10.0)
                        .center(),
                );
            }
            e = e.child(letters);
        }
        // The printable edge: a thin line on the sheet's side.
        e.child(
            el().absolute(edge_x, 0.0)
                .size(2.0, h)
                .fill(c(0xe5b94e))
                .inert(),
        )
    };
    let guard = s.film_guard_mm();
    if guard > 0.05 {
        let w = guard * z;
        out.push(strip(
            "film-guard",
            o[0] - w,
            w,
            "FILM GUARD",
            (w - 2.0).max(0.0),
            format!(
                "Film guard: {} of film the head can't print (the film's edge runs under the \
                 guard; printing starts at the line). Settings › Printers › Calibration › Film \
                 edge to print start.",
                s.fmt_len(guard)
            ),
        ));
    }
    let far = s.out_of_reach_mm();
    let far_guard = s.far_guard_mm();
    if far_guard > 0.05 {
        let w = far_guard * z;
        out.push(strip(
            "far-film-guard",
            o[0] + (s.roll_mm + far) * z,
            w,
            "FILM GUARD",
            // The printable edge line, unless an out-of-reach strip comes
            // first (it draws the line then).
            if far > 0.05 { -10.0 } else { 0.0 },
            format!(
                "Film guard: {} of the film's far edge under the guard, which the head \
                 can't print. Settings › Printers › Calibration › Far-side film guard.",
                s.fmt_len(far_guard)
            ),
        ));
    }
    if far > 0.05 {
        out.push(strip(
            "out-of-reach",
            o[0] + s.roll_mm * z,
            far * z,
            "OUT OF REACH",
            0.0,
            format!(
                "Out of reach: {} of film the carriage can't print. Measure your carriage travel \
                 to use it (Settings › Printers › Calibration › Measure…).",
                s.fmt_len(far)
            ),
        ));
    }
    out
}

/// Size of one hatch tile on screen, points.
const HATCH_PT: f32 = 32.0;

/// The hatch tile: 45° lines, seamless in both directions.
fn hatch() -> &'static rune::Pixels {
    thread_local! {
        static HATCH: &'static rune::Pixels = {
            let n = 64u32;
            let mut px = Vec::with_capacity((n * n * 4) as usize);
            for y in 0..n {
                for x in 0..n {
                    let on = (x + y) % 16 < 3;
                    px.extend_from_slice(if on { &[150, 156, 170, 170] } else { &[0, 0, 0, 0] });
                }
            }
            Box::leak(Box::new(rune::Pixels::from_rgba(n, n, px)))
        };
    }
    HATCH.with(|h| *h)
}

/// Output › Quality › Drop sizes (2 | 3), under Resolution: only where the
/// printer offers three drop sizes (720 × 1080 on both M1630s).
fn drop_sizes_row(s: &State) -> Option<El> {
    use crate::Drops;
    let three = s.offers_three_drops();
    let names: &[&str] = if three {
        &["Small only", "2", "3"]
    } else {
        &["Small only", "2"]
    };
    let at = Some(match s.drops() {
        Drops::SmallOnly => 0,
        Drops::Two => 1,
        Drops::Three => 2,
    });
    let mut seg = view_kit::Segmented::new("drop-sizes", names, at, |s: &mut State, i| {
        s.set_drops(match i {
            0 => Drops::SmallOnly,
            1 => Drops::Two,
            _ => Drops::Three,
        })
    })
    .help(0, "Only the small drop")
    .help(1, "Small and large drops");
    if three {
        seg = seg.help(2, "Adds the smallest drop for smoother light tones");
    }
    Some(view_kit::segmented_row("Drop sizes", seg))
}

/// The one-time 1.12.4 notice about the far-side film guard (the start-up
/// banner's information style).
fn far_guard_banner(s: &State, k: &Kit) -> Option<El> {
    if !s.far_guard_notice() {
        return None;
    }
    Some(
        row()
            .key("far-guard-banner")
            .w_full()
            .gap(12.0)
            .px(14.0)
            .py(10.0)
            .center_y()
            .fill(c(0x1d2a3a))
            .border_sides([0.0, 0.0, 1.0, 0.0], c(0x2e4a7a))
            .child(text("Film guard").font(type_::TITLE).color(c(0xb4d0ff)))
            .child(
                text(format!(
                    "OpenDTF now leaves room for a far-side film guard ({}), so the printable \
                     width is a little narrower. No guard on that side of your printer?",
                    s.fmt_len(s.far_guard_mm())
                ))
                .role("alert")
                .font(type_::LABEL)
                .color(txt())
                .grow(1.0)
                .shrink()
                .wrap(),
            )
            .child(
                rune_kit::Link::new("Settings…")
                    .on_press(|s: &mut State| {
                        s.open_prefs();
                        s.prefs_open_page(crate::prefs::Page::Calibration);
                    })
                    .build(k)
                    .key("far-guard-settings"),
            )
            .child(
                Button::new("Keep it")
                    .variant(ButtonVariant::Ghost)
                    .on_press(|s: &mut State| s.far_guard_notice_keep())
                    .build(k)
                    .key("far-guard-keep"),
            )
            .child(
                Button::new("No far guard")
                    .variant(ButtonVariant::Contrast)
                    .on_press(|s: &mut State| s.far_guard_notice_none())
                    .build(k)
                    .key("far-guard-none"),
            ),
    )
}

/// A full-resolution crop of an item's working image, for high zoom.
pub struct HiresCrop {
    /// The image it was cut from (by address) and the crop, image pixels.
    key: (usize, [u32; 4]),
    px: rune::Pixels,
}

/// Image pixels per crop tile edge: crops snap to this grid, so panning
/// re-cuts only when the view crosses a tile.
const HIRES_TILE: u32 = 256;
/// The largest crop cut (pixels per side); beyond it the display copy shows.
const HIRES_MAX: u32 = 4096;

/// At high zoom in the Image view (or with an editing tool), the part of
/// item `i` on screen from its full-resolution working image, nearest
/// neighbor; `None` when the display copy is already sharp enough.
fn hires_crop(s: &State, i: usize, it: &Item, r: [f32; 4]) -> Option<El> {
    if !s.shows_image() || s.compare.mode == crate::compare::Compare::Before {
        return None;
    }
    let img = &it.image;
    let (iw, ih) = (img.width(), img.height());
    if iw == 0 || ih == 0 || it.art.size().0 >= iw {
        return None;
    }
    let [x, y, w, h] = r;
    // Only when the display copy is upscaled on screen.
    if w <= it.art.size().0 as f32 * 1.25 {
        return None;
    }
    // The item's on-screen part, in image pixels.
    let o = s.sheet_origin();
    let [vw, vh] = s.view_size;
    let (vw, vh) = if vw > 0.0 && vh > 0.0 {
        (vw, vh)
    } else {
        (1440.0, 900.0)
    };
    let (sx, sy) = (o[0] + x, o[1] + y);
    let u0 = ((0.0 - sx) / w).clamp(0.0, 1.0);
    let u1 = ((vw - sx) / w).clamp(0.0, 1.0);
    let v0 = ((0.0 - sy) / h).clamp(0.0, 1.0);
    let v1 = ((vh - sy) / h).clamp(0.0, 1.0);
    if u1 <= u0 || v1 <= v0 {
        return None;
    }
    let t = HIRES_TILE;
    let snap_lo = |f: f32, n: u32| ((f * n as f32) as u32 / t).saturating_sub(1) * t;
    let snap_hi = |f: f32, n: u32| {
        (((f * n as f32).ceil() as u32).div_ceil(t) + 1)
            .saturating_mul(t)
            .min(n)
    };
    let (cx0, cx1) = (snap_lo(u0, iw), snap_hi(u1, iw));
    let (cy0, cy1) = (snap_lo(v0, ih), snap_hi(v1, ih));
    if cx1 <= cx0 || cy1 <= cy0 || cx1 - cx0 > HIRES_MAX || cy1 - cy0 > HIRES_MAX {
        return None;
    }
    let key = (std::sync::Arc::as_ptr(img) as usize, [cx0, cy0, cx1, cy1]);
    let mut cache = s.hires.lock().ok()?;
    let px = match cache.get(&i) {
        Some(c) if c.key == key => c.px.clone(),
        _ => {
            let crop =
                image::imageops::crop_imm(img.as_ref(), cx0, cy0, cx1 - cx0, cy1 - cy0).to_image();
            let px = rune::Pixels::from_rgba(crop.width(), crop.height(), crop.into_raw());
            cache.insert(
                i,
                HiresCrop {
                    key,
                    px: px.clone(),
                },
            );
            px
        }
    };
    let (fx, fy) = (w / iw as f32, h / ih as f32);
    Some(
        el().key(format!("hires-{i}"))
            .absolute(cx0 as f32 * fx, cy0 as f32 * fy)
            .size((cx1 - cx0) as f32 * fx, (cy1 - cy0) as f32 * fy)
            .pixels_fit(&px, SurfaceFit::Stretch)
            .image_filter(rune::ImageFilter::Nearest)
            .inert(),
    )
}
