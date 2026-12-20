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
    SegmentedControl,
};

use crate::device::Link;
use crate::icons;
use crate::print::{self, Plan};
use crate::view_edit;
use crate::view_kit::{self, SliderRow};
use crate::{
    Gesture, Item, PrintFlow, SECTIONS, State, Tool, WHITE_MODE_HINTS, WHITE_MODES, ZOOM_100,
};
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
            "Images".into(),
            opendtf_rip::color::IMAGE_EXTENSIONS
                .iter()
                .map(|e| e.to_string())
                .collect(),
        )],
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
fn link_chip(s: &State) -> (u32, String) {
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
    let name = s.usb.clone().unwrap_or_else(|| "Printer".into());
    match &s.link {
        Link::Absent => (0x6b7280, "Printer not connected".into()),
        Link::Checking => (0x9aa1ad, format!("{name} · checking…")),
        Link::Ready => (0x4cc38a, format!("{name} ready")),
        Link::Starting { percent } => (0x4c8dff, format!("Starting printer… {percent}%")),
        Link::NeedScript => (0xe0a030, format!("{name} · not started")),
        Link::Unverified { r400f, r40c0 } => {
            (0xe0a030, format!("{name} · status {r400f:02X}/{r40c0:02X}"))
        }
        Link::InUse if cfg!(windows) => (0xe0a030, format!("{name} · needs the printer driver?")),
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
    let transport = transport(s, k, layer);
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
                .build(k),
        )
        .child(
            ib(&icons::TRASH, "Delete (⌫)", has)
                .on_press(|s: &mut State| s.remove_selection())
                .build(k),
        )
        .child(
            ib(
                &icons::NEST,
                "Auto-nest all onto the least film (Edit → Auto-nest… for options)",
                s.items.len() > 1 && s.gang.running.is_none(),
            )
            .on_press(|s: &mut State| s.auto_nest())
            .build(k),
        )
        .child(vsep())
        .child(
            ib(&icons::UNDO, "Undo (⌘Z)", s.can_undo())
                .on_press(|s: &mut State| {
                    s.undo();
                })
                .build(k)
                .key("undo"),
        )
        .child(
            ib(&icons::REDO, "Redo (⇧⌘Z)", s.can_redo())
                .on_press(|s: &mut State| {
                    s.redo();
                })
                .build(k)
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
        // Printer menu (and on the start-up error banner).
        .child(print_button(s, k));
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
        .child(transport)
        .child(right)
}

/// The toolbar's printer transport: pause / resume and cancel for the running
/// job; jog the carriage (← →), feed the film (↓; reverse is not decoded) and
/// the jog & feed panel (step sizes, Home & cap). Every move runs on the
/// print worker through the driver's checked paths.
fn transport(s: &State, k: &Kit, layer: &mut Vec<El>) -> El {
    let ib = |ic: &'static Icon, help: String, enabled: bool| {
        IconButton::new(ic)
            .variant(rune_kit::IconButtonVariant::Ghost)
            .help(help)
            .disabled(!enabled)
    };
    let phase = s.print_flow.phase();
    let (pause_icon, pause_help, can_pause) = match phase {
        Some(print::Phase::Running) => (
            &icons::PAUSE,
            "Pause after the current pass (the head is capped after 1 min)".to_string(),
            true,
        ),
        Some(print::Phase::Pausing) => (
            &icons::PLAY,
            "Pausing after this pass… (press to keep printing)".to_string(),
            true,
        ),
        Some(print::Phase::Paused | print::Phase::PausedCapped) => {
            (&icons::PLAY, "Resume printing".to_string(), true)
        }
        Some(_) => (&icons::PAUSE, "Wait…".to_string(), false),
        None => (&icons::PAUSE, "Pause (while printing)".to_string(), false),
    };
    let can_cancel =
        phase.is_some_and(|p| !matches!(p, print::Phase::Canceling | print::Phase::Ended));
    let ready = s.manual_ready();
    let why = ready.err().unwrap_or("");
    let ok = ready.is_ok();
    let (jog, feed) = (s.jog_mm(), s.feed_mm());
    let help = |what: String| if ok { what } else { format!("{what}. {why}") };
    let step = Button::new(format!("{jog:.0} mm"))
        .variant(ButtonVariant::Ghost)
        .help("Carriage & film: step sizes, Home & cap".to_string())
        .on_press(|s: &mut State| s.jog_open = !s.jog_open)
        .build(k)
        .key("jog-step");
    let panel = jog_menu(s, k, step, layer);
    row()
        .key("transport")
        .gap(2.0)
        .padding(3.0)
        .radius(8.0)
        .fill(bg_app())
        .border(1.0, c(0x2a2e37))
        .center_y()
        .child(
            ib(pause_icon, pause_help, can_pause)
                .on_press(|s: &mut State| s.toggle_pause())
                .build(k)
                .key("pause"),
        )
        .child(
            ib(&icons::CANCEL, "Cancel printing…".to_string(), can_cancel)
                .on_press(|s: &mut State| s.request_cancel_print())
                .build(k)
                .key("cancel-print"),
        )
        .child(vsep())
        .child(
            ib(
                &icons::FEED_BACK,
                "Reverse film feed isn't supported (never decoded): forward only".to_string(),
                false,
            )
            .build(k),
        )
        .child(
            ib(
                &icons::FEED_FWD,
                help(format!("Feed the film forward {feed:.0} mm")),
                ok,
            )
            .on_press(|s: &mut State| s.manual(print::ManualOp::Feed(s.feed_mm())))
            .build(k)
            .key("feed-fwd"),
        )
        .child(
            ib(
                &icons::LEFT,
                help(format!("Carriage {jog:.0} mm toward home")),
                ok,
            )
            .on_press(|s: &mut State| s.manual(print::ManualOp::Jog(-s.jog_mm())))
            .build(k)
            .key("jog-left"),
        )
        .child(
            ib(
                &icons::RIGHT,
                help(format!("Carriage {jog:.0} mm away from home")),
                ok,
            )
            .on_press(|s: &mut State| s.manual(print::ManualOp::Jog(s.jog_mm())))
            .build(k)
            .key("jog-right"),
        )
        .child(panel)
}

/// The jog & feed panel: carriage and film step sizes, the moves, Home & cap.
fn jog_menu(s: &State, k: &Kit, trigger: El, layer: &mut Vec<El>) -> El {
    use opendtf_usb::jog::{FEED_STEPS_MM, JOG_STEPS_MM};
    let ready = s.manual_ready();
    let ok = ready.is_ok();
    let names = |v: &[f64; 3]| -> Vec<String> { v.iter().map(|m| format!("{m:.0} mm")).collect() };
    let jog_names = names(&JOG_STEPS_MM);
    let feed_names = names(&FEED_STEPS_MM);
    let jn: Vec<&str> = jog_names.iter().map(String::as_str).collect();
    let fn_: Vec<&str> = feed_names.iter().map(String::as_str).collect();
    let btn = |key: &'static str, t: String, f: fn(&mut State)| {
        Button::new(t)
            .variant(ButtonVariant::Outline)
            .disabled(!ok)
            .on_press(move |s: &mut State| {
                s.jog_open = false;
                f(s)
            })
            .build(k)
            .key(key)
    };
    let (jog, feed) = (s.jog_mm(), s.feed_mm());
    let mut body = col()
        .w_full()
        .gap(10.0)
        .child(label("Carriage step"))
        .child(
            SegmentedControl::new(&jn, Some(s.jog_step))
                .on_pick(|s: &mut State, i, _| s.jog_step = i)
                .width(None)
                .build(k),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .child(btn(
                    "jog-menu-left",
                    format!("← {jog:.0} mm toward home"),
                    |s| s.manual(print::ManualOp::Jog(-s.jog_mm())),
                ))
                .child(btn(
                    "jog-menu-right",
                    format!("{jog:.0} mm away →"),
                    |s| s.manual(print::ManualOp::Jog(s.jog_mm())),
                )),
        )
        .child(label("Film feed (forward only)"))
        .child(
            SegmentedControl::new(&fn_, Some(s.feed_step))
                .on_pick(|s: &mut State, i, _| s.feed_step = i)
                .width(None)
                .build(k),
        )
        .child(btn("feed-menu", format!("↓ Feed {feed:.0} mm"), |s| {
            s.manual(print::ManualOp::Feed(s.feed_mm()))
        }))
        .child(btn("home-cap", "Home & cap".into(), |s| {
            s.manual(print::ManualOp::HomeAndCap)
        }))
        .child(notice(
            "Moves are checked: the cap tray goes down first, the carriage stays inside the \
             calibrated travel, and every move is verified. After a carriage move the head is \
             uncapped: press Home & cap when you're done.",
            c(0x4c8dff),
        ));
    if let Err(e) = ready {
        body = body.child(
            text(e)
                .font(type_::LABEL)
                .color(c(0xe5b94e))
                .w_full()
                .wrap(),
        );
    }
    Popover::new("jog-menu")
        .trigger(trigger)
        .title("Carriage & film")
        .placement(Placement::Bottom)
        .width(340.0)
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

fn print_button(s: &State, k: &Kit) -> El {
    let (label, help) = match &s.print_flow {
        PrintFlow::Printing { progress, .. } => (
            match progress.control.phase() {
                print::Phase::Running | print::Phase::Ended => {
                    format!("Printing {}%", progress.percent())
                }
                ph => format!(
                    "{} {}%",
                    ph.label().trim_end_matches('…'),
                    progress.percent()
                ),
            },
            "One job at a time: this sheet is printing".to_string(),
        ),
        _ if s.items.is_empty() => ("Print sheet".into(), "Add artwork first".into()),
        _ => (
            "Print sheet".into(),
            "Plan the job, then print it on the M1630 Pro".into(),
        ),
    };
    let idle = matches!(s.print_flow, PrintFlow::Idle);
    Button::new(label)
        .variant(ButtonVariant::Contrast)
        .disabled(!idle || s.items.is_empty())
        .help(help)
        .on_press(|s: &mut State| s.request_print())
        .build(k)
        .key("print")
}

/// Plan rows for the confirmation dialog.
fn plan_rows(s: &State, p: &Plan) -> El {
    let mins = (p.est_secs / 60.0).floor();
    let secs = p.est_secs - mins * 60.0;
    let mut col_el = col()
        .w_full()
        .gap(8.0)
        .child(kv(
            if p.nozzle_check {
                "Pattern"
            } else {
                "Orientation"
            },
            if p.nozzle_check {
                "All 180 nozzles × 6 ink rows"
            } else if s.print.mirror {
                "Mirrored for transfer"
            } else {
                "Not mirrored (reads as on screen)"
            },
        ))
        .child(kv(
            "Passes",
            if p.nozzle_check {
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
                "Feather",
                format!(
                    "{} · {}-row step",
                    if p.step_rows() == 16 {
                        "Fine"
                    } else {
                        "Standard"
                    },
                    p.step_rows()
                ),
            )
        }))
        .children((!p.nozzle_check).then(|| kv("Direction", p.direction.label())))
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
                print::secs_per_pass(p.direction),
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

/// "Print sheet" confirmation: the plan, the safety question, Print / Cancel.
fn print_dialog(s: &State, k: &Kit, layer: &mut Vec<El>) {
    if !s.print_flow.dialog_open() {
        return;
    }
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
            Button::new("Print")
                .variant(ButtonVariant::Contrast)
                .disabled(!can_print)
                .on_press(|s: &mut State| s.confirm_print())
                .build(k)
                .key("print-go"),
        );
    let nozzle = matches!(&s.print_flow, PrintFlow::Confirm(p) if p.plan.nozzle_check);
    let title = if nozzle {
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
        .child(col().w_full().gap(14.0).child(body).children(ask))
        .footer(actions)
        .build(k, layer);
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
            .child(
                Button::new("Dismiss")
                    .variant(ButtonVariant::Ghost)
                    .on_press(|s: &mut State| s.banner = None)
                    .build(k),
            ),
    )
}

/// Start-up needs the user's capture once, or the start-up failed.
fn startup_banner(s: &State, k: &Kit) -> Option<El> {
    let (title, msg, fill, edge, ink) = match &s.link {
        Link::NeedScript => (
            "Start-up",
            "Choose your start-up capture once (a USB capture of the vendor software starting the printer)."
                .to_string(),
            0x1d2a3a,
            0x2e4a7a,
            0xb4d0ff,
        ),
        Link::Failed(e) => (
            "Start-up failed",
            format!("{e}\nCheck the printer, then press Start printer to try again."),
            0x3a1d22,
            0x7a2e37,
            0xffb4b4,
        ),
        _ => return None,
    };
    let need = s.link == Link::NeedScript;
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
            .child(if need {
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

fn tool_rail(s: &State, k: &Kit, layer: &mut Vec<El>) -> El {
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
        let ic: &'static Icon = match t {
            Tool::Select => &icons::SELECT,
            Tool::Pan => &icons::PAN,
            Tool::Crop => &icons::CROP,
            Tool::RemoveBg => &icons::ERASE_BG,
            Tool::Wand => &icons::WAND,
            Tool::Adjust => &icons::ADJUST,
            Tool::Halftone => &icons::HALFTONE,
            Tool::Text => &icons::TEXT,
            Tool::Eyedropper => &icons::DROPPER,
        };
        let t = *t;
        let active = s.shown_tool() == t;
        rail = rail.child(
            IconButton::new(ic)
                .variant(rune_kit::IconButtonVariant::Ghost)
                .help(format!("{} ({})", t.name(), t.key()))
                .pressed(active)
                .size_px(40.0, 40.0)
                .on_press(move |s: &mut State| s.set_tool(t))
                .build(k),
        );
    }
    rail.child(el().grow(1.0))
        .child(el().size(26.0, 1.0).fill(c(0x2e333d)).my(4.0))
        .child(maintenance_menu(s, k, layer))
}

/// The maintenance panel on the tool rail: nozzle check, head cleaning,
/// load ink, each with what it does and how long it takes. Each opens its
/// confirmation dialog; none starts while a job or another operation runs.
fn maintenance_menu(s: &State, k: &Kit, layer: &mut Vec<El>) -> El {
    use print::MaintOp;
    let idle = matches!(s.print_flow, PrintFlow::Idle) && !print::busy();
    let trigger = IconButton::new(&icons::WRENCH)
        .variant(rune_kit::IconButtonVariant::Ghost)
        .help("Maintenance: nozzle check, head cleaning, load ink".to_string())
        .pressed(s.maint_open || s.print_flow.maintaining().is_some())
        .size_px(40.0, 40.0)
        .on_press(|s: &mut State| s.maint_open = !s.maint_open)
        .build(k)
        .key("maintenance");
    let action = |key: &'static str, title: &str, what: &str, time: &str, f: fn(&mut State)| {
        let mut r = row()
            .key(key)
            .role("button")
            .label(title.to_string())
            .focusable(idle)
            .w_full()
            .gap(12.0)
            .px(10.0)
            .py(9.0)
            .radius(8.0)
            .center_y()
            .child(
                col()
                    .gap(3.0)
                    .grow(1.0)
                    .shrink()
                    .child(text(title.to_string()).font(type_::BODY).color(if idle {
                        txt()
                    } else {
                        muted()
                    }))
                    .child(
                        text(what.to_string())
                            .font(type_::LABEL)
                            .color(muted())
                            .w_full()
                            .wrap(),
                    ),
            )
            .child(text(time.to_string()).font(type_::LABEL).color(muted()))
            .child(icon(&icons::CHEVRON_RIGHT, 14.0).color(muted()));
        if idle {
            r = r
                .hover(c(0x23272f))
                .cursor(Cursor::Pointer)
                .on_press(move |s: &mut State| f(s));
        }
        r
    };
    let mut body = col()
        .w_full()
        .gap(2.0)
        .child(action(
            "maint-nozzle",
            "Nozzle check",
            "Prints all 180 nozzles of every ink row",
            "≈ 20 s",
            |s| s.request_nozzle_check(),
        ))
        .child(action(
            "maint-clean",
            MaintOp::Clean.title(),
            MaintOp::Clean.summary(),
            MaintOp::Clean.duration(),
            |s| s.request_maint(MaintOp::Clean),
        ))
        .child(action(
            "maint-load-ink",
            MaintOp::LoadInk.title(),
            MaintOp::LoadInk.summary(),
            MaintOp::LoadInk.duration(),
            |s| s.request_maint(MaintOp::LoadInk),
        ))
        .child(action(
            "maint-cut",
            MaintOp::Cut.title(),
            MaintOp::Cut.summary(),
            MaintOp::Cut.duration(),
            |s| s.request_maint(MaintOp::Cut),
        ));
    if !idle {
        body = body.child(
            text("Busy: wait for the running job to finish.")
                .font(type_::LABEL)
                .color(c(0xe5b94e))
                .px(10.0)
                .py(6.0),
        );
    }
    Popover::new("maintenance-panel")
        .trigger(trigger)
        .title("Maintenance")
        .placement(Placement::RightEnd)
        .width(380.0)
        .child(body)
        .open(s.maint_open)
        .on_close(|s: &mut State| s.maint_open = false)
        .build(k, layer)
}

/// Confirmation for head cleaning / load ink: what happens, how long, the
/// safety question, Start / Cancel.
fn maint_dialog(s: &State, k: &Kit, layer: &mut Vec<El>) {
    let PrintFlow::MaintConfirm(op) = s.print_flow else {
        return;
    };
    let mut body = col().w_full().gap(8.0);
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
            Button::new(match op {
                print::MaintOp::Clean => "Clean the head",
                print::MaintOp::LoadInk => "Load ink",
                print::MaintOp::Cut => "Cut the film",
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
}

fn layers(s: &State, k: &Kit) -> El {
    let mut list = col().w_full().gap(2.0).px(8.0);
    for (i, it) in s.items.iter().enumerate() {
        list = list.child(layer_row(i, it, s));
    }
    if s.items.is_empty() {
        list = list.child(label("Nothing on the sheet yet").px(6.0));
    }
    let mut pre = col()
        .w_full()
        .gap(8.0)
        .padding(14.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], line())
        .child(text("PREFLIGHT").font(type_::SECTION).color(muted()));
    let checks = s.preflight_checks();
    if checks.is_empty() {
        pre = pre.child(label("Add artwork to check it."));
    }
    for (ok, msg, fix) in checks {
        let mut body = col()
            .grow(1.0)
            .shrink()
            .min_w(0.0)
            .gap(6.0)
            .child(text(msg).font(type_::LABEL).color(txt()).w_full().wrap());
        if let Some(crate::PreflightFix::SolidEdges) = fix {
            body = body.child(
                Button::new("Remove ghost pixels".to_string())
                    .variant(ButtonVariant::Outline)
                    .control_size(rune_kit::ControlSize::Small)
                    .help(
                        "Ghost pixels are semi-transparent pixels around soft edges, shadows and glows. \
                         Every pixel becomes fully opaque or fully clear (cutoff 50 %), so no speckled \
                         white halo prints around the design. Undo reverts it; the cutoff is under \
                         Remove background → Edges."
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
                        .variant(rune_kit::IconButtonVariant::Ghost)
                        .help("Add artwork".to_string())
                        .on_press(|_: &mut State, tx: &mut Tx| open_dialog(tx))
                        .build(k),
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
        .child(pre)
}

// ── canvas ────────────────────────────────────────────────────────────

fn view_layer<'a>(s: &State, p: &'a crate::Preview) -> &'a rune::Pixels {
    match s.layer {
        0 => &p.garment,
        1 => &p.layers[4],
        n => &p.layers[n - 2],
    }
}

/// What item `i` shows in the current preview mode (the canvas and the
/// navigator): the untouched art while Before is held, the edited art in
/// Image mode or while editing, else its print preview layer (`None` until
/// that's rendered).
/// The garment color behind the artwork in the Image view, when the sheet
/// is previewed on a garment (halftones and knockouts show the shirt).
pub fn garment_backdrop(s: &State) -> Option<Color> {
    s.print
        .garment
        .filter(|_| s.shows_image())
        .map(crate::view_edit::rgb_color)
}

pub fn item_pixels<'a>(s: &State, i: usize, it: &'a Item) -> Option<&'a rune::Pixels> {
    if s.before_view && s.tool.edits() && s.primary() == Some(i) {
        Some(&it.before)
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
        || (s.tool == Tool::Halftone && s.tools.pick == crate::tools::Pick::Garment);
    let mut body = el()
        .key(format!("placed-{i}"))
        .role("img")
        .label(it.name.clone())
        .absolute(x, y)
        .size(w, h)
        .cursor(if picking {
            Cursor::Crosshair
        } else {
            Cursor::Pointer
        });
    if let Some(g) = garment_backdrop(s) {
        body = body.fill(g);
    }
    body = match item_pixels(s, i, it) {
        Some(p) => body.pixels_fit(p, SurfaceFit::Fill),
        None => body
            .fill(c(0x2f333c))
            .pixels_fit(&it.thumb, SurfaceFit::Fit),
    };
    let body = body.on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| {
        let z = s.zoom;
        let (u, v) = (d.x / d.w.max(1.0), d.y / d.h.max(1.0));
        match (s.tool, d.phase) {
            // Picking tools act on the pixel under the pointer.
            (Tool::Eyedropper, Phase::Down) => s.pick_color(i, u, v),
            (Tool::Adjust, Phase::Down) if s.tools.pick != crate::tools::Pick::None => {
                s.pick_replace(i, u, v)
            }
            (Tool::Halftone, Phase::Down) if s.tools.pick == crate::tools::Pick::Garment => {
                s.pick_garment(i, u, v)
            }
            (Tool::RemoveBg, Phase::Down) => s.remove_bg_at(i, u, v, false),
            (Tool::Wand, Phase::Down) => s.remove_bg_at(i, u, v, true),
            (Tool::Eyedropper | Tool::RemoveBg | Tool::Wand | Tool::Pan, _) => {}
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
                    // The whole selection moves with the pointer, as a group.
                    s.move_selection(x + d.dx / z - b[0], y + d.dy / z - b[1]);
                }
            }
            (_, Phase::Up) => {
                let moved = d.dx != 0.0 || d.dy != 0.0;
                if let Some(Gesture::Move { collapse, .. }) = s.gesture.take() {
                    s.end_gesture(moved);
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
        .on_drag(move |s: &mut State, d: &mut Drag, _| {
            let z = s.zoom;
            match d.phase {
                Phase::Down => {
                    s.begin_gesture();
                    s.gesture = Some(Gesture::Resize { w: s.items[i].w_mm })
                }
                Phase::Move => {
                    if let Some(Gesture::Resize { w }) = s.gesture {
                        s.set_width(w + d.dx / z, false);
                    }
                }
                Phase::Up => {
                    s.gesture = None;
                    let w = s.items[i].w_mm;
                    s.set_width(w, true);
                    s.end_gesture(d.dx != 0.0);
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
    let outline = match (selected, multi) {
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

fn canvas(s: &State, k: &Kit) -> El {
    let z = s.zoom;
    let len = s.length_mm();
    let fill = if !s.shows_image() && matches!(s.layer, 2..=5) {
        paper()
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
        .on_drag(|s: &mut State, d: &mut Drag, tx: &mut Tx| {
            let m = tx.mods();
            let z = s.zoom;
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
    }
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
    sheet = sheet.children(group_box(s)).children(marquee_box(s));

    let body = if s.items.is_empty() {
        col()
            .key("empty")
            .w_full()
            .grow(1.0)
            .center()
            .child(
                col()
                    .w(480.0)
                    .padding(40.0)
                    .gap(12.0)
                    .center()
                    .radius(14.0)
                    .border(1.0, c(0x2a2e37))
                    .fill(bg_panel())
                    .child(icon(&icons::ADD, 28.0).color(muted()))
                    .child(text("Drop artwork onto the sheet").font(type_::TITLE).color(txt()))
                    .child(
                        text("PNG, TIFF or JPEG. Transparent areas get no ink and no white. Drop several files to gang them on one sheet.")
                            .font(type_::BODY)
                            .color(muted())
                            .w_full()
                            .wrap()
                            .center(),
                    )
                    .child(Button::new("Add artwork…").variant(ButtonVariant::Contrast).on_press(|_: &mut State, tx: &mut Tx| open_dialog(tx)).build(k)),
            )
    } else {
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

/// A compact icon action (Arrange rows, Transform): 28 × 26, ghost, tooltip.
pub fn tool_icon(
    k: &Kit,
    ic: &'static Icon,
    help: String,
    enabled: bool,
    f: impl Fn(&mut State) + 'static,
) -> El {
    IconButton::new(ic)
        .variant(rune_kit::IconButtonVariant::Ghost)
        .help(help)
        .disabled(!enabled)
        .size_px(28.0, 26.0)
        .on_press(move |s: &mut State| f(s))
        .build(k)
}

fn thin_sep() -> El {
    el().size(1.0, 16.0).fill(c(0x2e333d)).mx(2.0)
}

/// The align / distribute row and the "Align to" + order row.
fn align_rows(s: &State, k: &Kit) -> El {
    let to_sel = s.aligns_to_selection();
    let target = if to_sel {
        "to the selection"
    } else {
        "to the media"
    };
    let mut aligns = row().w_full().gap(0.0).center_y().key("align-row");
    for (n, a) in crate::Align::ALL.into_iter().enumerate() {
        if n == 3 {
            aligns = aligns.child(thin_sep());
        }
        let ic: &'static Icon = match a {
            crate::Align::Left => &icons::ALIGN_LEFT,
            crate::Align::HCenter => &icons::ALIGN_HCENTER,
            crate::Align::Right => &icons::ALIGN_RIGHT,
            crate::Align::Top => &icons::ALIGN_TOP,
            crate::Align::VMiddle => &icons::ALIGN_VMIDDLE,
            crate::Align::Bottom => &icons::ALIGN_BOTTOM,
        };
        aligns = aligns.child(
            tool_icon(k, ic, format!("{} {target}", a.name()), true, move |s| {
                s.align(a)
            })
            .key(format!("align-{n}")),
        );
    }
    let dist = s.can_distribute();
    let need = if dist { "" } else { " (select 3 or more)" };
    aligns = aligns
        .child(el().grow(1.0))
        .child(
            tool_icon(
                k,
                &icons::DIST_H,
                format!("Distribute horizontally: equal gaps{need}"),
                dist,
                |s| s.distribute(true),
            )
            .key("distribute-h"),
        )
        .child(
            tool_icon(
                k,
                &icons::DIST_V,
                format!("Distribute vertically: equal gaps{need}"),
                dist,
                |s| s.distribute(false),
            )
            .key("distribute-v"),
        );
    let multi = s.is_multi();
    let to = view_kit::Segmented::new(
        "align-to",
        &["Selection", "Media"],
        Some(if multi { s.align_media as usize } else { 1 }),
        |s: &mut State, i| s.align_media = i == 1,
    )
    .help(0, "Align the items to each other (two or more selected)")
    .help(1, "Align each item to the roll or sheet")
    .disabled(0, !multi)
    .build();
    let order = row()
        .gap(0.0)
        .center_y()
        .child(tool_icon(
            k,
            &icons::BRING_FORWARD,
            "Bring forward (⌘])".into(),
            s.can_restack(1),
            |s| {
                s.restack(1);
            },
        ))
        .child(tool_icon(
            k,
            &icons::SEND_BACKWARD,
            "Send backward (⌘[)".into(),
            s.can_restack(-1),
            |s| {
                s.restack(-1);
            },
        ));
    view_kit::rows().child(aligns).child(view_kit::control_row(
        "Align to",
        row()
            .w_full()
            .gap(6.0)
            .center_y()
            .child(col().grow(1.0).shrink().min_w(0.0).child(to))
            .child(order),
    ))
}

/// Two fields side by side, equal widths.
fn field_pair(a: El, b: El) -> El {
    row()
        .w_full()
        .gap(8.0)
        .child(col().grow(1.0).shrink().min_w(0.0).child(a))
        .child(col().grow(1.0).shrink().min_w(0.0).child(b))
}

fn arrange(s: &State, k: &Kit) -> El {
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
        row()
            .w_full()
            .min_h(20.0)
            .gap(8.0)
            .center_y()
            .child(
                view_kit::value(it.name.clone())
                    .max_lines(1)
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0)
                    .key("arrange-title"),
            )
            .child(view_kit::label(format!("{:.0} dpi", it.dpi())))
    };
    view_kit::rows()
        .child(head)
        .child(field_pair(num_field(0, "X", s, k), num_field(1, "Y", s, k)))
        .child(field_pair(num_field(2, "W", s, k), num_field(3, "H", s, k)))
        .children((!s.is_multi()).then(|| crate::view_tools::upscale_compact(s, k)))
        .child(view_kit::divider())
        .child(align_rows(s, k))
        .child(view_kit::divider())
        .child(crate::view_gang::arrange_rows(s, k))
}

fn ink_volume(s: &State, k: &Kit) -> El {
    let cov = s
        .item()
        .and_then(|it| it.preview.as_ref())
        .map(|p| p.coverage);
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
        .help("All four channels together")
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
            .help(format!("{name} ink volume"))
            .build(s, k),
        );
    }
    let dot_max_default = PROFILE_DOT_MAX * 100.0;
    body.child(view_kit::info_row(
        "Coverage",
        cov.map(|c| {
            format!(
                "K {:.0} · C {:.0} · M {:.0} · Y {:.0} %",
                c[0], c[1], c[2], c[3]
            )
        })
        .unwrap_or_default(),
    ))
    .child(view_kit::group_label("Drops"))
    .child(view_kit::segmented_row(
        "Drop sizes",
        view_kit::Segmented::new(
            "drops",
            &["Small only", "Small + large"],
            Some(s.print.large_drops as usize),
            |s: &mut State, i| s.set_print(|p| p.large_drops = i == 1),
        ),
    ))
    .child(view_kit::row_note(if s.print.large_drops {
        "5 + 7.5 pl"
    } else {
        "5 pl"
    }))
    .child(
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
        (true, None) if s.item().is_some() => {
            Some("This item has no spot white channel, so it gets no white.".into())
        }
        (true, None) => (!any_spot)
            .then(|| "No artwork has a spot white channel, so nothing gets white.".into()),
        (false, Some(sp)) => Some(format!(
            "This item has a spot white channel (“{}”). It is ignored unless the mode is Spot channel.",
            sp.name
        )),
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
    body = body.child(view_kit::group_label("Edges")).child(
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
                "Under darks",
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
            .shown(if s.print.dark_reduce > 0.0 {
                format!("{:.0}%", s.print.dark_reduce * 100.0)
            } else {
                "Off".into()
            })
            .default(0.0)
            .help("Reduce white under darks")
            .build(s, k),
        );
        if s.print.dark_reduce > 0.0 {
            let knock_default = crate::Print::default().black_knockout * 100.0;
            body = body
                .child(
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
                    .shown(format!("≤ {:.0}%", s.print.black_knockout * 100.0))
                    .default(knock_default)
                    .help("Black knockout: no white at or below this luminance")
                    .build(s, k),
                )
                .child(view_kit::row_note(
                    "For dark garments: the shirt shows through as the shadows.",
                ));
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
        .children(dbl.then(|| view_kit::row_note("≈ 2.5× the passes")))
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
                    c.auto_profile = true;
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
            view_kit::value(cm.printer_name())
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .wrap(),
        )
        .child(
            small("Load…")
                .help(
                    "Load the printer's profile package (.pmm) or a CMYK output profile (.icc)"
                        .to_string(),
                )
                .on_press(|_: &mut State, tx: &mut Tx| printer_profile_dialog(tx))
                .build(k)
                .key("printer-load"),
        );
    let mut body = view_kit::rows().child(printer);
    if managed {
        body = body.child(
            row().w_full().child(el().w(view_kit::LABEL_W)).child(
                small("Use built-in profile")
                    .on_press(|s: &mut State| {
                        s.set_color(|c| {
                            c.printer = None;
                            c.auto_profile = false;
                        });
                        s.set_print(|p| p.dot_max = crate::Print::default().dot_max);
                    })
                    .build(k),
            ),
        );
    }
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
        return body.child(view_kit::note(
            "OpenDTF's built-in M1630 profile, fitted to the printer's own profile package: close to it (on average about 1 ΔE), ink limits included. Load the package (.pmm) to use it exactly.",
        ));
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
    body.child(view_kit::note(
        "Preview is a soft proof through the printer profile. Dot cap and ink volume still apply on top.",
    ))
}

fn output(s: &State, k: &Kit, layer: &mut Vec<El>) -> El {
    let dbl = s.print.white_volume == WhiteVolume::Double && !s.print.white_off;
    let margin_default = crate::Print::default().margin_mm;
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
        .child(
            SliderRow::new(
                "margin",
                "Start margin",
                s.print.margin_mm,
                0.0..=150.0,
                |s: &mut State, v, _| s.set_print(|p| p.margin_mm = v),
            )
            .step(1.0)
            .unit("mm")
            .default(margin_default)
            .help("Distance from the home end to the first printed row")
            .build(s, k),
        )
        // ── Quality
        .child(view_kit::group_label("Quality"))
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
            .help(0, "40-row film step, 2–3 passes per row (Colorbox feather 70)")
            .help(
                1,
                "16-row film step, 5–6 passes per row: smoother, ≈ 2.5× the passes (Colorbox feather 100)",
            ),
        ))
        .child(view_kit::row_note(if dbl {
            "Double white always prints Fine"
        } else {
            match s.print.feather {
                WeaveStep::Standard => "Faster · 2–3 passes per row",
                WeaveStep::Fine => "Smoother · ≈ 2.5× the passes",
            }
        }))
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
        .child(view_kit::row_note(match s.print.direction {
            PrintDirection::Bidirectional => "Prints both ways · fastest",
            PrintDirection::Unidirectional => "Sharper edges · ≈ 1.75× the time",
        }))
        // ── Finishing
        .child(view_kit::group_label("Finishing"))
        .child(view_kit::switch_row(
            k,
            "auto-cut",
            "Automatic cutter",
            Some("After the job: feed 100 mm, cut, back 60 mm"),
            s.print.auto_cut,
            |s: &mut State| s.set_print(|p| p.auto_cut = !p.auto_cut),
        ))
        // ── Job
        .child(view_kit::group_label("Job"))
        .child(view_kit::info_row("Resolution", "720 × 1440 dpi"))
        .child(view_kit::info_row(
            "Inks",
            if s.print.large_drops {
                "K C M Y W · 2 drop sizes"
            } else {
                "K C M Y small · W 2 sizes"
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
    col()
        .key("inspector")
        .w(320.0)
        .h_full()
        .fill(bg_panel())
        .border_sides([0.0, 0.0, 0.0, 1.0], line())
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(crate::view_preview::preview_panel(s))
        .child(section(0, s, arrange(s, k), None))
        .child(section(
            1,
            s,
            ink_volume(s, k),
            Some(format!(
                "Total {}",
                view_kit::fmt_value(vol_total as f32, 1.0, "%", true)
            )),
        ))
        .child(section(2, s, white(s, k, layer), None))
        .child(section(3, s, color(s, k, layer), None))
        .child(section(4, s, output(s, k, layer), Some(s.preset_label())))
        .child(section(
            5,
            s,
            view_edit::media_section(s, k, layer),
            Some(s.media.describe()),
        ))
}

// ── status bar & root ─────────────────────────────────────────────────

fn status_bar(s: &State, k: &Kit, layer: &mut Vec<El>) -> El {
    let printing = s.print_flow.printing();
    let maint = s.print_flow.maintaining();
    let manual = s.print_flow.manual();
    let msg = if let Some((op, p)) = maint {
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
            _ if p.last.starts_with("pass ") => format!("Printing {}", p.last),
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
    } else if let Some(m) = &s.message {
        m.clone()
    } else {
        "Ready".to_string()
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
        (Some(n), Link::Ready) => format!("{n} · Ready"),
        (Some(n), _) => format!("{n} · USB 2.0"),
        (None, _) => "No printer".to_string(),
    };
    let fraction = match (printing.or(maint.map(|m| m.1)), &s.link) {
        (Some(p), _) => Some(p.done as f32 / p.total.max(1) as f32),
        (None, Link::Starting { percent }) => Some(*percent as f32 / 100.0),
        _ => None,
    };
    let progress = fraction.map(|f| {
        let k = Kit::neutral(crate::theme::dark());
        Progress::new(Some(f)).build(&k).w(160.0)
    });
    row()
        .key("status")
        .w_full()
        .h(34.0)
        .px(14.0)
        .gap(18.0)
        .center_y()
        .fill(bg_panel())
        .border_sides([1.0, 0.0, 0.0, 0.0], line())
        .child(crate::view_project::project_chip(s))
        .child(vsep())
        .child(
            row()
                .gap(6.0)
                .center_y()
                .child(el().size(8.0, 8.0).radius(4.0).fill(c(link_chip(s).0)))
                .child(value(link)),
        )
        .children(progress)
        .child(
            text(msg)
                .role("status")
                .font(type_::LABEL)
                .color(muted())
                .max_lines(1)
                .shrink(),
        )
        .child(el().grow(1.0))
        .child(label(format!(
            "{} {} × {} · {} {}",
            if s.media.kind == crate::media::MediaKind::Sheet {
                "Sheet"
            } else {
                "Roll"
            },
            s.fmt_len(s.roll_mm),
            s.fmt_len(s.length_mm()),
            s.items.len(),
            if s.items.len() == 1 { "item" } else { "items" }
        )))
        .child(crate::view_project::cost_chip(s, k, layer))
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
        .w(60.0)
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
    let k = Kit::neutral(dark);
    let mut layer = Vec::new();
    let menubar = view_edit::menu_bar(s, cx, &k, &mut layer);
    // With an in-window menu bar the window buttons sit beside it instead.
    let inset = if menubar.is_some() {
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
        .children(startup_banner(s, &k))
        .children(banner(s, &k))
        .child(
            row()
                .w_full()
                .grow(1.0)
                .shrink()
                .min_h(0.0)
                .child(tool_rail(s, &k, &mut layer))
                .child(layers(s, &k))
                .child(canvas(s, &k))
                .child(inspector(s, &k, &mut layer)),
        )
        .child(status_bar(s, &k, &mut layer))
        .on_drop_files(|s: &mut State, files: &[PathBuf], tx: &mut Tx| {
            crate::open_files(s, files, tx)
        });
    print_dialog(s, &k, &mut layer);
    maint_dialog(s, &k, &mut layer);
    cancel_dialog(s, &k, &mut layer);
    view_edit::help_dialog(s, &k, &mut layer);
    crate::view_project::dialogs(s, &k, &mut layer);
    crate::view_prefs::dialog(s, &k, &mut layer);
    crate::view_gang::dialogs(s, &k, &mut layer);
    // Key releases reach the root wherever focus is (Space ends the hand).
    rune_kit::root(body, layer)
        .on_key_up(|s: &mut State, ev: &rune::KeyEvent, _: &mut Tx| crate::keys::on_key_up(s, ev))
}
