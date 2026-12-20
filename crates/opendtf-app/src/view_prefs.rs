//! The Preferences window (⌘,): a sidebar of sections and their settings.
//! Every change applies and saves at once (`State::set_prefs`); defaults
//! apply to the next new sheet (File → New) and the next launch.

use rune::tok::type_;
use rune::{Cursor, El, col, el, row, text};
use rune_kit::{
    Button, ButtonVariant, Dialog, Kit, NumberField, SegmentedControl, Select, SelectAppearance,
    Switch,
};

use crate::State;
use crate::device::{self, Link};
use crate::media::{self, MediaKind, ROLL_WIDTHS, SHEETS};
use crate::prefs::{self, AUTOSAVE_CHOICES, F_GAP, F_MARGIN, F_ROLL_W, F_SHEET_H, F_SHEET_W};
use crate::theme::Theme;
use crate::view::{c, kv, label, muted, txt};

const SIDEBAR_W: f32 = 150.0;
const CONTENT_W: f32 = 420.0;
/// The tallest a tab's settings get before they scroll.
const CONTENT_MAX_H: f32 = 520.0;

pub fn dialog(s: &State, k: &Kit, layer: &mut Vec<El>) {
    if !s.prefs.open {
        return;
    }
    let body = row().w_full().gap(16.0).child(sidebar(s)).child(
        col()
            .w(CONTENT_W)
            .min_h(380.0)
            .gap(12.0)
            .child(
                text(prefs::TABS[s.prefs.tab])
                    .font(type_::TITLE)
                    .color(txt()),
            )
            .child(
                // Long tabs (Printer) scroll instead of running over the footer.
                col()
                    .w_full()
                    .max_h(CONTENT_MAX_H)
                    .min_h(0.0)
                    .scroll(rune::ScrollSpec {
                        stick_bottom: false,
                    })
                    .child(match s.prefs.tab {
                        0 => defaults(s, k, layer),
                        1 => appearance(s, k),
                        2 => behavior(s, k, layer),
                        3 => printer(s, k),
                        _ => costs(s, k),
                    }),
            ),
    );
    let footer = row()
        .w_full()
        .px(16.0)
        .py(12.0)
        .gap(8.0)
        .center_y()
        .child(
            label("Changes apply and save at once.")
                .grow(1.0)
                .shrink()
                .min_w(0.0),
        )
        .child(
            Button::new("Done")
                .variant(ButtonVariant::Contrast)
                .on_press(|s: &mut State| s.close_prefs())
                .build(k)
                .key("prefs-done"),
        );
    Dialog::new(
        "prefs",
        if cfg!(target_os = "macos") {
            "Settings"
        } else {
            "Preferences"
        },
    )
    .width(SIDEBAR_W + CONTENT_W + 16.0 + 40.0)
    .fit()
    .body_padded(true)
    .open(true)
    .on_close(|s: &mut State| s.close_prefs())
    .child(body)
    .footer(footer)
    .build(k, layer);
}

fn sidebar(s: &State) -> El {
    let mut list = col().w(SIDEBAR_W).gap(2.0);
    for (i, name) in prefs::TABS.iter().enumerate() {
        let on = s.prefs.tab == i;
        list = list.child(
            row()
                .key(format!("prefs-tab-{i}"))
                .role("tab")
                .label(name.to_string())
                .focusable(true)
                .w_full()
                .px(10.0)
                .py(7.0)
                .radius(6.0)
                .fill(if on {
                    c(0x23304a)
                } else {
                    c(0x17191e).alpha(0.0)
                })
                .hover(if on { c(0x283754) } else { c(0x23272f) })
                .cursor(Cursor::Pointer)
                .child(text(name.to_string()).font(type_::LABEL).color(if on {
                    txt()
                } else {
                    muted()
                }))
                .on_press(move |s: &mut State| {
                    s.prefs.tab = i;
                    s.prefs.select = None;
                }),
        );
    }
    list
}

/// Windows: which USB driver the printer uses, and the switch between
/// OpenDTF's and the Lancelot driver (for Colorbox).
fn driver_section(k: &Kit) -> Vec<El> {
    use crate::driver::{self, DriverKind, Target};
    let d = driver::snapshot();
    let now = match (&d.switching, &d.kind) {
        (Some(Target::OpenDtf), _) => "Switching to OpenDTF's driver…".to_string(),
        (Some(Target::Lancelot), _) => "Switching to the Lancelot driver…".to_string(),
        (None, _) if d.querying && d.kind.is_none() => "Checking…".to_string(),
        (None, Some(k)) => k.describe(),
        (None, None) => "Unknown (Windows didn't say)".to_string(),
    };
    let mut out = vec![
        sep(),
        row()
            .w_full()
            .center_y()
            .child(heading("Printer driver").grow(1.0))
            .children(driver::scripts_dir().map(|_| {
                Button::new("Check again")
                    .variant(ButtonVariant::Ghost)
                    .on_press(|_: &mut State| driver::refresh())
                    .build(k)
                    .key("prefs-driver-refresh")
            })),
        kv("Driver", now),
        hint(
            "A printer has one driver at a time: OpenDTF prints through OpenDTF's \
             driver (WinUSB), Colorbox through the Lancelot driver. Switch any \
             time; Windows asks for administrator rights. You can keep Colorbox \
             installed.",
        ),
    ];
    if driver::scripts_dir().is_none() {
        out.push(hint(
            "The switch comes with the installed app (driver folder not found next to OpenDTF.exe).",
        ));
    } else {
        let on = d.switching.is_none();
        let btn = |title: &'static str, key: &'static str, to: Target, primary: bool| {
            let mut b = Button::new(title).variant(if primary {
                ButtonVariant::Neutral
            } else {
                ButtonVariant::Ghost
            });
            if on {
                b = b.on_press(move |s: &mut State| s.switch_driver(to));
            } else {
                b = b.disabled(true);
            }
            b.build(k).key(key)
        };
        out.push(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(btn(
                    "Use with OpenDTF",
                    "prefs-driver-opendtf",
                    Target::OpenDtf,
                    d.kind != Some(DriverKind::OpenDtf),
                ))
                .child(btn(
                    "Switch back to Lancelot",
                    "prefs-driver-lancelot",
                    Target::Lancelot,
                    false,
                )),
        );
    }
    out.extend(d.note.map(|n| hint(n).key("prefs-driver-note")));
    out
}

/// A folder with the home folder shown as `~` (shorter, and no user name).
fn short_home(d: &std::path::Path) -> String {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    match home.map(std::path::PathBuf::from) {
        Some(h) if d.starts_with(&h) => {
            let rest = d.strip_prefix(&h).unwrap_or(d);
            let sep = std::path::MAIN_SEPARATOR;
            format!("~{sep}{}", rest.display())
        }
        _ => d.display().to_string(),
    }
}

fn heading(t: &str) -> El {
    text(t.to_string()).font(type_::LABEL).color(txt())
}

fn hint(t: impl Into<String>) -> El {
    label(t).w_full().wrap()
}

/// A command to type, in a monospaced chip.
fn code(t: &str) -> El {
    row()
        .w_full()
        .px(10.0)
        .py(6.0)
        .radius(6.0)
        .fill(c(0x1d2027))
        .border(1.0, c(0x2a2e37))
        .child(text(t.to_string()).font(type_::LABEL.mono()).color(txt()))
}

fn sep() -> El {
    el().w_full().h(1.0).fill(c(0x262a33)).my(2.0)
}

fn field(s: &State, k: &Kit, i: usize, name: &'static str, suffix: &str, mm: bool) -> El {
    let inch = s.inch && mm;
    NumberField::new(&s.prefs.fields[i])
        .label(name)
        .prefix(name)
        .suffix(suffix.to_string())
        .range(0.0..=100_000.0)
        .step(if inch { 0.1 } else { 1.0 })
        .decimals(if inch { 2 } else { 0 })
        .on_edit(move |s: &mut State| &mut s.prefs.fields[i])
        .on_commit(move |s: &mut State, v| s.commit_prefs_field(i, v))
        .build(k)
        .key(format!("prefs-field-{i}"))
        .w_full()
}

fn pair(a: El, b: El) -> El {
    row()
        .w_full()
        .gap(8.0)
        .child(col().grow(1.0).shrink().min_w(0.0).child(a))
        .child(col().grow(1.0).shrink().min_w(0.0).child(b))
}

fn toggle_select(s: &mut State, key: &'static str) {
    s.prefs.select = if s.prefs.select == Some(key) {
        None
    } else {
        Some(key)
    };
}

// ── Defaults ──────────────────────────────────────────────────────────

fn defaults(s: &State, k: &Kit, layer: &mut Vec<El>) -> El {
    let p = &s.prefs.prefs;
    let m = p.media;
    let unit = s.unit();
    let kind = SegmentedControl::new(
        &["Roll", "Sheet"],
        Some((m.kind == MediaKind::Sheet) as usize),
    )
    .on_pick(|s: &mut State, i, _| {
        s.set_prefs(|p| {
            p.media.kind = if i == 1 {
                MediaKind::Sheet
            } else {
                MediaKind::Roll
            }
        })
    })
    .width(None)
    .build(k);
    let mut body = col()
        .w_full()
        .gap(10.0)
        .child(heading("Media for new sheets"))
        .child(kind);
    match m.kind {
        MediaKind::Roll => {
            let names: Vec<&str> = ROLL_WIDTHS.iter().map(|r| r.0).collect();
            body = body.child(
                Select::new("prefs-roll", &names)
                    .label("Roll width")
                    .appearance(SelectAppearance::Field)
                    .width(CONTENT_W)
                    .current(Some(ROLL_WIDTHS[m.roll_preset.min(media::CUSTOM_ROLL)].0))
                    .open(s.prefs.select == Some("prefs-media"))
                    .on_toggle(|s: &mut State| toggle_select(s, "prefs-media"))
                    .on_close(|s: &mut State| s.prefs.select = None)
                    .on_choose(|s: &mut State, v: &str, _| {
                        s.prefs.select = None;
                        if let Some(i) = ROLL_WIDTHS.iter().position(|r| r.0 == v) {
                            s.set_prefs(|p| p.media.roll_preset = i);
                        }
                    })
                    .build(k, layer),
            );
            if m.roll_preset == media::CUSTOM_ROLL {
                body = body.child(field(s, k, F_ROLL_W, "W", unit, true));
            }
        }
        MediaKind::Sheet => {
            let names: Vec<&str> = SHEETS.iter().map(|r| r.0).collect();
            body = body.child(
                Select::new("prefs-sheet", &names)
                    .label("Sheet size")
                    .appearance(SelectAppearance::Field)
                    .width(CONTENT_W)
                    .current(Some(SHEETS[m.sheet_preset.min(media::CUSTOM_SHEET)].0))
                    .open(s.prefs.select == Some("prefs-media"))
                    .on_toggle(|s: &mut State| toggle_select(s, "prefs-media"))
                    .on_close(|s: &mut State| s.prefs.select = None)
                    .on_choose(|s: &mut State, v: &str, _| {
                        s.prefs.select = None;
                        if let Some(i) = SHEETS.iter().position(|r| r.0 == v) {
                            s.set_prefs(|p| p.media.sheet_preset = i);
                        }
                    })
                    .build(k, layer),
            );
            if m.sheet_preset == media::CUSTOM_SHEET {
                body = body.child(pair(
                    field(s, k, F_SHEET_W, "W", unit, true),
                    field(s, k, F_SHEET_H, "H", unit, true),
                ));
            }
        }
    }
    body.child(sep())
        .child(heading("Layout"))
        .child(pair(
            field(s, k, F_MARGIN, "Start margin", "mm", false),
            field(s, k, F_GAP, "Gap", unit, true),
        ))
        .child(hint(
            "The start margin is how far from the carriage's home end printing \
             begins; the gap spaces new and auto-nested items.",
        ))
        .child(sep())
        .child(heading("Units"))
        .child(
            SegmentedControl::new(&["Inches", "Millimeters"], Some((!p.inch) as usize))
                .on_pick(|s: &mut State, i, _| {
                    s.set_prefs(|p| p.inch = i == 0);
                    // Units are a display choice: switch now, not only on New.
                    s.set_inch(i == 0);
                    s.sync_prefs_fields();
                })
                .width(None)
                .build(k),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(
                    hint("New sheets start with these; File → New applies them now.")
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0),
                )
                .child(
                    Button::new("Apply to this sheet")
                        .variant(ButtonVariant::Ghost)
                        .on_press(|s: &mut State| {
                            s.checkpoint();
                            s.apply_prefs_defaults();
                            s.message = Some("Defaults applied to this sheet.".into());
                        })
                        .build(k)
                        .key("prefs-apply"),
                ),
        )
}

// ── Appearance ────────────────────────────────────────────────────────

fn appearance(s: &State, k: &Kit) -> El {
    let names: Vec<&str> = Theme::ALL.iter().map(|t| t.name()).collect();
    let cur = Theme::ALL.iter().position(|t| *t == s.prefs.prefs.theme);
    col()
        .w_full()
        .gap(10.0)
        .child(heading("Theme"))
        .child(
            SegmentedControl::new(&names, cur)
                .on_pick(|s: &mut State, i, tx| {
                    let t = Theme::ALL[i.min(2)];
                    s.set_prefs(|p| p.theme = t);
                    // Native chrome (title bar, menus, file dialogs) follows.
                    tx.set_color_scheme(t.scheme());
                })
                .width(None)
                .build(k),
        )
        .child(hint(
            "System follows macOS (or your desktop's) light or dark appearance. \
             The canvas around the sheet stays neutral gray in either theme, so \
             artwork colors read the same.",
        ))
}

// ── Behavior ──────────────────────────────────────────────────────────

fn behavior(s: &State, k: &Kit, layer: &mut Vec<El>) -> El {
    let p = &s.prefs.prefs;
    let names: Vec<&str> = AUTOSAVE_CHOICES.iter().map(|a| a.1).collect();
    let cur = AUTOSAVE_CHOICES
        .iter()
        .find(|a| a.0 == p.autosave_secs)
        .map_or("Every 2 minutes", |a| a.1);
    col()
        .w_full()
        .gap(10.0)
        .child(heading("Crash recovery"))
        .child(
            Select::new("prefs-autosave", &names)
                .label("Autosave")
                .appearance(SelectAppearance::Field)
                .width(CONTENT_W)
                .current(Some(cur))
                .open(s.prefs.select == Some("prefs-autosave"))
                .on_toggle(|s: &mut State| toggle_select(s, "prefs-autosave"))
                .on_close(|s: &mut State| s.prefs.select = None)
                .on_choose(|s: &mut State, v: &str, _| {
                    s.prefs.select = None;
                    if let Some(a) = AUTOSAVE_CHOICES.iter().find(|a| a.1 == v) {
                        s.set_prefs(|p| p.autosave_secs = a.0);
                    }
                })
                .build(k, layer),
        )
        .child(hint(
            "Unsaved work is kept in a recovery file at this interval and offered \
             after a crash. It never overwrites your project.",
        ))
        .child(sep())
        .child(heading("Window"))
        .child(
            Switch::new(p.rulers)
                .label("Show rulers")
                .on_toggle(|s: &mut State| {
                    let on = !s.prefs.prefs.rulers;
                    s.set_prefs(|p| p.rulers = on);
                    s.rulers = on;
                })
                .build(k),
        )
        .child(
            Switch::new(p.open_last)
                .label("Open the last project on launch")
                .on_toggle(|s: &mut State| s.set_prefs(|p| p.open_last = !p.open_last))
                .build(k),
        )
}

// ── Printer ───────────────────────────────────────────────────────────

fn printer(s: &State, k: &Kit) -> El {
    use opendtf_protocol::motion::DEFAULT_MAX_TRAVEL;
    use opendtf_protocol::profile::PrinterProfile;
    let (profile, err) = PrinterProfile::load();
    let travel = profile.effective_max_travel();
    let calibrated = profile.max_travel != DEFAULT_MAX_TRAVEL;
    let script = device::script_saved();
    let status = match &s.link {
        Link::Absent => "Not connected".to_string(),
        Link::Ready => "Started (ready)".to_string(),
        Link::NeedScript => "Needs start-up; no script saved yet".to_string(),
        Link::Starting { percent } => format!("Starting… {percent}%"),
        Link::Failed(e) => format!("Start-up failed: {e}"),
        Link::Checking => "Checking…".to_string(),
        Link::InUse => crate::device::NO_ACCESS.to_string(),
        Link::Busy => "Busy with its own routine".to_string(),
        Link::Unverified { r400f, r40c0 } => format!("Status {r400f:02X}/{r40c0:02X} (unverified)"),
    };
    col()
        .w_full()
        .gap(10.0)
        .child(heading("Carriage travel"))
        .child(kv(
            "Max travel",
            format!(
                "{travel} counts · {}",
                if calibrated { "calibrated" } else { "default" }
            ),
        ))
        .child(kv(
            "Printable width",
            format!(
                "{} at the {:.0} mm margin",
                s.fmt_len(media::printable_width_mm(
                    s.print.margin_mm,
                    profile.max_travel
                )),
                s.print.margin_mm
            ),
        ))
        .children(err.map(|e| hint(format!("printer.toml: {e}")).key("prefs-travel-err")))
        .child(hint(
            "Read-only here. To calibrate, quit OpenDTF and run in Terminal \
             (a dry run; add --i-am-at-the-printer to move the carriage):",
        ))
        .child(code("opendtf travel-test --from 13000 --to 13930"))
        .child(hint(
            "It steps out in small checked moves, stops at the end sensor, caps \
             the head and saves the travel to printer.toml.",
        ))
        .child(sep())
        .child(heading("Start-up"))
        .child(kv("Printer", status))
        .child(kv(
            "Start-up",
            if script {
                "Your recorded script (startup-script.bin)"
            } else {
                "Built in (no capture needed)"
            },
        ))
        .child(hint(
            "OpenDTF starts the M1630 Pro with its own generated start-up. A \
             startup-script.bin in the settings folder overrides it; delete the \
             file to go back to the built-in one.",
        ))
        .children(
            opendtf_protocol::startup::default_script_path()
                .and_then(|p| p.parent().map(short_home))
                .map(|d| hint(format!("Settings folder: {d}"))),
        )
        .children(
            crate::driver::shown()
                .then(|| driver_section(k))
                .into_iter()
                .flatten(),
        )
        .child(sep())
        .child(heading("Panel"))
        .child(
            Switch::new(s.prefs.prefs.keep_alive)
                .label("Keep the printer's panel on the ready screen")
                .on_toggle(|s: &mut State| s.set_prefs(|p| p.keep_alive = !p.keep_alive))
                .build(k),
        )
        .child(hint(
            "While the printer is idle, OpenDTF refreshes its panel every 1.5 s, \
             as the vendor software does, and answers its keys: LEFT / RIGHT move \
             the carriage by the jog step, DOWN / UP move the film by the feed \
             step, RETURN brings the carriage home and caps, ENTER opens the \
             panel menu (nozzle check, head clean, cut film, home & cap). During \
             a print, RETURN then ENTER cancels it. Turn off to leave the panel \
             alone (keys and the cutting switch are then ignored, and the CLI \
             can use the printer while OpenDTF runs).",
        ))
        .child(sep())
        .child(heading("Output"))
        .child(crate::view_kit::switch_row(
            k,
            "manual-cutter",
            "Manual cutter (Film Cutting Switch)",
            Some(
                "Hold the printer's Film Cutting Switch for a moment to cut the film \
                 where it is (no feed). Off: the switch is ignored. Needs the panel \
                 keep-alive.",
            ),
            s.prefs.prefs.manual_cutter,
            |s: &mut State| s.set_prefs(|p| p.manual_cutter = !p.manual_cutter),
        ))
}

// ── Costs ─────────────────────────────────────────────────────────────

fn costs(s: &State, k: &Kit) -> El {
    col()
        .w_full()
        .gap(10.0)
        .child(crate::view_project::prices_body(s, k))
        .child(hint(
            "Used for the cost estimates in the status bar and the print dialog. \
             Saved in prices.json next to the other settings.",
        ))
}
