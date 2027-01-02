//! The menu bar: File, Edit, View, Printer, Help. One `MenuItem` tree serves
//! the native menu bar (macOS; Windows/Linux where supported) and the
//! in-window bar drawn when the OS has none (`rune_kit::Menubar::native`).
//!
//! Every item with a key equivalent is `keys_first`: the window's key handler
//! (`keys::on_key`) sees the chord first, so a focused text or number field
//! keeps its keys; the item itself skips a chord that arrives while typing.

use std::cell::RefCell;

use rune::{AppHandle, MenuItem, Shortcut, Tx};

use crate::keys::{self, Action};
use crate::{Help, State};

/// The chord reached the item only because nobody else took it while a
/// field had focus: leave it alone.
fn typing(tx: &Tx) -> bool {
    tx.key_fallback().is_some() && tx.text_focused()
}

fn act(s: &mut State, tx: &mut Tx, a: Action) {
    if !typing(tx) {
        keys::run(s, a, tx);
    }
}

fn keyed(item: MenuItem<State>, chord: &str) -> MenuItem<State> {
    match chord.parse::<Shortcut>() {
        Ok(k) => item.key_equivalent(k).keys_first(),
        Err(_) => item,
    }
}

/// The menu tree for the current state. `native`: macOS already has the
/// standard Undo / Redo / Select All items (they reach the window as keys),
/// so the native bar leaves them out.
pub fn items(s: &State, native: bool) -> Vec<MenuItem<State>> {
    let has = s.has_selection();
    let idle = s.idle();
    // Printer actions: idle, and not blocked by the Lancelot driver.
    let usb_ok = idle && s.driver_blocked().is_none();
    let mut v = vec![
        keyed(
            MenuItem::new("New project", |s: &mut State, tx: &mut Tx| {
                act(s, tx, Action::NewProject)
            })
            .id("file-new")
            .menu("File"),
            "mod+n",
        ),
        keyed(
            MenuItem::new("Open project…", |s: &mut State, tx: &mut Tx| {
                act(s, tx, Action::OpenProject)
            })
            .id("file-open")
            .menu("File"),
            "mod+shift+o",
        ),
        recent_menu(s),
        MenuItem::separator().menu("File"),
        keyed(
            MenuItem::new("Save project", |s: &mut State, tx: &mut Tx| {
                act(s, tx, Action::Save)
            })
            .id("file-save")
            .menu("File"),
            "mod+s",
        ),
        keyed(
            MenuItem::new("Save project as…", |s: &mut State, tx: &mut Tx| {
                act(s, tx, Action::SaveAs)
            })
            .id("file-save-as")
            .menu("File"),
            "mod+shift+s",
        ),
        MenuItem::new("Embed images in project", |s: &mut State, _: &mut Tx| {
            s.project.embed = !s.project.embed
        })
        .id("file-embed")
        .menu("File")
        .checked(s.project.embed),
        MenuItem::separator().menu("File"),
        keyed(
            MenuItem::new("Add artwork…", |s: &mut State, tx: &mut Tx| {
                act(s, tx, Action::AddArtwork)
            })
            .id("file-add")
            .menu("File"),
            "mod+o",
        ),
        keyed(
            MenuItem::new("Print sheet…", |s: &mut State, tx: &mut Tx| {
                act(s, tx, Action::Print)
            })
            .id("file-print")
            .menu("File")
            .enabled(native || (idle && !s.items.is_empty())),
            "mod+p",
        ),
        keyed(
            MenuItem::new("Add sheet to queue", |s: &mut State, tx: &mut Tx| {
                act(s, tx, Action::AddToQueue)
            })
            .id("file-add-queue")
            .menu("File")
            .enabled(native || !s.items.is_empty()),
            "mod+shift+p",
        ),
        keyed(
            MenuItem::new("Export…", |s: &mut State, tx: &mut Tx| {
                act(s, tx, Action::Export)
            })
            .id("file-export")
            .menu("File")
            .enabled(native || !s.items.is_empty()),
            "mod+e",
        ),
        MenuItem::new("Customer proof…", |s: &mut State, _: &mut Tx| {
            s.open_proof()
        })
        .id("file-proof")
        .menu("File")
        .enabled(native || !s.items.is_empty()),
        MenuItem::separator().menu("File"),
        keyed(
            // Through `on_quit_request`: unsaved changes are asked about.
            MenuItem::new("Quit OpenDTF", |_: &mut State, tx: &mut Tx| {
                tx.request_quit()
            })
            .id("file-quit")
            .menu("File"),
            "mod+q",
        ),
    ];
    v.push(settings_item());
    if !native {
        v.push(keyed(
            MenuItem::new(s.undo_title(), |s: &mut State, tx: &mut Tx| {
                act(s, tx, Action::Undo)
            })
            .id("edit-undo")
            .menu("Edit")
            .enabled(s.can_undo()),
            "mod+z",
        ));
        v.push(keyed(
            MenuItem::new(s.redo_title(), |s: &mut State, tx: &mut Tx| {
                act(s, tx, Action::Redo)
            })
            .id("edit-redo")
            .menu("Edit")
            .enabled(s.can_redo()),
            "mod+shift+z",
        ));
        v.push(MenuItem::separator().menu("Edit"));
    }
    v.push(keyed(
        MenuItem::new("Duplicate", |s: &mut State, tx: &mut Tx| {
            act(s, tx, Action::Duplicate)
        })
        .id("edit-duplicate")
        .menu("Edit")
        .enabled(native || has),
        "mod+d",
    ));
    v.push(
        MenuItem::new("Delete", |s: &mut State, tx: &mut Tx| {
            act(s, tx, Action::Delete)
        })
        .id("edit-delete")
        .menu("Edit")
        .enabled(native || has),
    );
    if !native {
        v.push(keyed(
            MenuItem::new("Select all", |s: &mut State, tx: &mut Tx| {
                act(s, tx, Action::SelectAll)
            })
            .id("edit-select-all")
            .menu("Edit")
            .enabled(!s.items.is_empty()),
            "mod+a",
        ));
    }
    v.push(MenuItem::separator().menu("Edit"));
    v.push(keyed(
        MenuItem::new("Bring forward", |s: &mut State, tx: &mut Tx| {
            act(s, tx, Action::BringForward)
        })
        .id("edit-forward")
        .menu("Edit")
        .enabled(native || has),
        "mod+bracketright",
    ));
    v.push(keyed(
        MenuItem::new("Send backward", |s: &mut State, tx: &mut Tx| {
            act(s, tx, Action::SendBackward)
        })
        .id("edit-backward")
        .menu("Edit")
        .enabled(native || has),
        "mod+bracketleft",
    ));
    v.push(MenuItem::separator().menu("Edit"));
    v.push(
        MenuItem::new("Copies…", |s: &mut State, tx: &mut Tx| {
            if !typing(tx) && s.has_selection() && !s.modal_open() {
                s.gang.copies_open = true;
            }
        })
        .id("edit-copies")
        .menu("Edit")
        .enabled(native || has),
    );
    v.push(
        MenuItem::new("Step and repeat…", |s: &mut State, tx: &mut Tx| {
            if !typing(tx) && !s.modal_open() {
                s.open_step_repeat();
            }
        })
        .id("edit-step-repeat")
        .menu("Edit")
        .enabled(native || has),
    );
    v.push(
        MenuItem::new("Auto-nest…", |s: &mut State, tx: &mut Tx| {
            if !typing(tx) && !s.modal_open() && s.items.len() > 1 {
                s.gang.nest_open = true;
            }
        })
        .id("edit-nest")
        .menu("Edit")
        .enabled(native || s.items.len() > 1),
    );
    v.extend([
        keyed(
            MenuItem::new("Zoom in", |s: &mut State, tx: &mut Tx| {
                act(s, tx, Action::ZoomIn)
            })
            .id("view-zoom-in")
            .menu("View"),
            "mod+equal",
        ),
        keyed(
            MenuItem::new("Zoom out", |s: &mut State, tx: &mut Tx| {
                act(s, tx, Action::ZoomOut)
            })
            .id("view-zoom-out")
            .menu("View"),
            "mod+minus",
        ),
        keyed(
            MenuItem::new("Fit sheet", |s: &mut State, tx: &mut Tx| {
                act(s, tx, Action::Fit)
            })
            .id("view-fit")
            .menu("View"),
            "mod+0",
        ),
        keyed(
            MenuItem::new("Fit selection", |s: &mut State, tx: &mut Tx| {
                act(s, tx, Action::FitSelection)
            })
            .id("view-fit-selection")
            .menu("View")
            .enabled(native || s.has_selection()),
            "mod+alt+0",
        ),
        keyed(
            MenuItem::new("Actual size (100 %)", |s: &mut State, tx: &mut Tx| {
                act(s, tx, Action::ActualSize)
            })
            .id("view-100")
            .menu("View"),
            "mod+1",
        ),
        MenuItem::separator().menu("View"),
        keyed(
            MenuItem::new("Print preview", |s: &mut State, tx: &mut Tx| {
                act(s, tx, Action::TogglePreview)
            })
            .id("view-print-preview")
            .menu("View")
            .checked(s.preview() != 0),
            "mod+y",
        ),
    ]);
    // One entry per canvas preview (keys 1–7), checked like a radio group.
    const PICK: [fn(&mut State, &mut Tx); 7] = [
        |s, tx| act(s, tx, Action::Preview(0)),
        |s, tx| act(s, tx, Action::Preview(1)),
        |s, tx| act(s, tx, Action::Preview(2)),
        |s, tx| act(s, tx, Action::Preview(3)),
        |s, tx| act(s, tx, Action::Preview(4)),
        |s, tx| act(s, tx, Action::Preview(5)),
        |s, tx| act(s, tx, Action::Preview(6)),
    ];
    for (i, name) in crate::PREVIEWS.iter().enumerate() {
        let title = match i {
            0 => "Image".to_string(),
            1 => "Print simulation".to_string(),
            2 => "White underbase".to_string(),
            _ => format!("{name} ink"),
        };
        v.push(keyed(
            MenuItem::new(title, PICK[i])
                .id(format!("view-preview-{i}"))
                .menu("View")
                .checked(s.preview() == i),
            &(i + 1).to_string(),
        ));
    }
    v.extend([
        MenuItem::separator().menu("View"),
        keyed(
            MenuItem::new("Queue", |s: &mut State, tx: &mut Tx| {
                act(s, tx, Action::ShowQueue)
            })
            .id("view-queue")
            .menu("View")
            .checked(queue_shown(s, crate::queue::Tab::Queue)),
            "mod+shift+j",
        ),
        keyed(
            MenuItem::new("History", |s: &mut State, tx: &mut Tx| {
                act(s, tx, Action::ShowHistory)
            })
            .id("view-history")
            .menu("View")
            .checked(queue_shown(s, crate::queue::Tab::History)),
            "mod+shift+h",
        ),
        MenuItem::separator().menu("View"),
        keyed(
            MenuItem::new("Show rulers", |s: &mut State, tx: &mut Tx| {
                act(s, tx, Action::ToggleRulers)
            })
            .id("view-rulers")
            .menu("View")
            .checked(s.rulers),
            "mod+r",
        ),
        keyed(
            MenuItem::new("Show grid", |s: &mut State, tx: &mut Tx| {
                act(s, tx, Action::ToggleGrid)
            })
            .id("view-grid")
            .menu("View")
            .checked(s.prefs.prefs.snap.show_grid),
            "mod+quote",
        ),
        MenuItem::separator().menu("View"),
        keyed(
            MenuItem::new("Snap", |s: &mut State, tx: &mut Tx| {
                act(s, tx, Action::ToggleSnap)
            })
            .id("view-snap")
            .menu("View")
            .checked(s.prefs.prefs.snap.enabled),
            "mod+shift+semicolon",
        ),
        snap_menu(s),
        MenuItem::separator().menu("View"),
        MenuItem::new("Units: inches", |s: &mut State, _: &mut Tx| {
            s.set_inch(true)
        })
        .id("view-inch")
        .menu("View")
        .checked(s.inch),
        MenuItem::new("Units: millimeters", |s: &mut State, _: &mut Tx| {
            s.set_inch(false)
        })
        .id("view-mm")
        .menu("View")
        .checked(!s.inch),
        MenuItem::new("Start printer", |s: &mut State, tx: &mut Tx| {
            if !typing(tx) {
                s.request_start(None)
            }
        })
        .id("printer-start")
        .menu("Printer")
        .enabled(native || (s.link.present() && usb_ok)),
        MenuItem::separator().menu("Printer"),
        MenuItem::new("Nozzle check…", |s: &mut State, _: &mut Tx| {
            s.request_nozzle_check()
        })
        .id("printer-nozzle")
        .menu("Printer")
        .enabled(native || usb_ok),
        MenuItem::new("Head cleaning…", |s: &mut State, _: &mut Tx| {
            s.request_maint(crate::print::MaintOp::Clean)
        })
        .id("printer-clean")
        .menu("Printer")
        .enabled(native || usb_ok),
        MenuItem::new(
            "Try the cleaning station again",
            |s: &mut State, _: &mut Tx| s.station_retry(),
        )
        .id("printer-station-retry")
        .menu("Printer"),
        MenuItem::new("Power flush…", |s: &mut State, _: &mut Tx| {
            s.request_maint(crate::print::MaintOp::PowerFlush)
        })
        .id("printer-power-flush")
        .menu("Printer")
        .enabled(native || usb_ok),
        MenuItem::new("Load ink…", |s: &mut State, _: &mut Tx| {
            s.request_maint(crate::print::MaintOp::LoadInk)
        })
        .id("printer-load-ink")
        .menu("Printer")
        .enabled(native || usb_ok),
        // Moved here from Settings: the waste bottle was emptied (OpenDTF
        // asks how full it was and learns from it).
        MenuItem::new(
            "I emptied the waste bottle…",
            |s: &mut State, _: &mut Tx| s.waste_ask(),
        )
        .id("printer-waste-emptied")
        .menu("Printer"),
        MenuItem::new("Print LPI test sheet…", |s: &mut State, _: &mut Tx| {
            s.open_lpi_test()
        })
        .id("printer-lpi-test")
        .menu("Printer")
        .enabled(native || usb_ok),
        MenuItem::separator().menu("Printer"),
        MenuItem::new("Carriage & film…", |s: &mut State, _: &mut Tx| {
            s.jog_open = true
        })
        .id("printer-jog")
        .menu("Printer")
        .enabled(native || usb_ok),
        MenuItem::new("Home & cap", |s: &mut State, _: &mut Tx| {
            s.manual(crate::print::ManualOp::HomeAndCap)
        })
        .id("printer-home-cap")
        .menu("Printer")
        .enabled(native || usb_ok),
        MenuItem::separator().menu("Printer"),
        MenuItem::new(
            if s.print_flow
                .phase()
                .is_some_and(|p| p != crate::print::Phase::Running)
            {
                "Resume printing"
            } else {
                "Pause printing"
            },
            |s: &mut State, _: &mut Tx| s.toggle_pause(),
        )
        .id("printer-pause")
        .menu("Printer")
        .enabled(native || s.print_flow.printing().is_some()),
        MenuItem::new("Cancel printing…", |s: &mut State, _: &mut Tx| {
            s.request_cancel_print()
        })
        .id("printer-cancel")
        .menu("Printer")
        .enabled(native || s.print_flow.printing().is_some()),
        MenuItem::new("Getting started", |s: &mut State, _: &mut Tx| {
            s.help = Some(Help::GettingStarted)
        })
        .id("help-start")
        .menu("Help"),
        MenuItem::new("Set up OpenDTF again…", |s: &mut State, _: &mut Tx| {
            s.open_onboarding_again()
        })
        .id("help-setup")
        .menu("Help"),
        MenuItem::new("Quick tour", |s: &mut State, _: &mut Tx| {
            s.open_quick_tour()
        })
        .id("help-tour")
        .menu("Help"),
        MenuItem::new("Keyboard shortcuts", |s: &mut State, _: &mut Tx| {
            s.help = Some(Help::Shortcuts)
        })
        .id("help-shortcuts")
        .menu("Help"),
        MenuItem::new("Printable care checklist", |s: &mut State, tx: &mut Tx| {
            s.open_care_checklist(tx)
        })
        .id("help-checklist")
        .menu("Help"),
        MenuItem::new("Check for Updates…", |s: &mut State, _: &mut Tx| {
            s.check_updates_now()
        })
        .id("help-updates")
        .menu("Help"),
        MenuItem::separator().menu("Help"),
        MenuItem::new("Report a problem…", |s: &mut State, tx: &mut Tx| {
            s.report_problem(tx)
        })
        .id("help-report")
        .menu("Help"),
        MenuItem::new("Export support bundle…", |s: &mut State, tx: &mut Tx| {
            s.export_support_bundle(tx)
        })
        .id("help-support-bundle")
        .menu("Help"),
        MenuItem::separator().menu("Help"),
        MenuItem::new("About OpenDTF", |s: &mut State, _: &mut Tx| {
            s.help = Some(Help::About)
        })
        .id("help-about")
        .menu("Help"),
    ]);
    // View › Show printer tools (Settings › General › Printer tools), after the units.
    let at = v
        .iter()
        .position(|i| i.item_id() == "view-mm")
        .map_or(v.len(), |i| i + 1);
    v.insert(
        at,
        MenuItem::new("Show printer tools", |s: &mut State, tx: &mut Tx| {
            if !typing(tx) {
                let on = !s.printer_tools();
                s.set_printer_tools(on);
            }
        })
        .id("view-printer-tools")
        .menu("View")
        .checked(s.printer_tools()),
    );
    v.insert(at, MenuItem::separator().menu("View"));
    // Design only (Settings › General › Printer tools off): no printing, queue,
    // history or Printer menu.
    if !s.printer_tools() {
        v = design_only(v, s.desktop_print_only());
    }
    v
}

fn menu_name(i: &MenuItem<State>) -> Option<&str> {
    match i.location() {
        rune::MenuLocation::Named(m) => Some(m.as_str()),
        _ => None,
    }
}

/// The menus without the printer's items (and without the separators
/// that would be left doubled).
/// With a desktop printer added, File › Print… stays.
fn design_only(v: Vec<MenuItem<State>>, desktop: bool) -> Vec<MenuItem<State>> {
    let mut out: Vec<MenuItem<State>> = Vec::with_capacity(v.len());
    for i in v {
        let keep = desktop && i.item_id() == "file-print";
        if !keep && (menu_name(&i) == Some("Printer") || is_printer_item(i.item_id())) {
            continue;
        }
        if i.is_separator() {
            let prev = out.iter().rev().find(|o| menu_name(o) == menu_name(&i));
            if prev.is_none_or(|p| p.is_separator()) {
                continue;
            }
        }
        out.push(i);
    }
    out
}

/// The menu items for printing on the M1630 Pro (left out in design-only
/// mode): Print sheet, the queue and history, and the whole Printer menu.
pub fn is_printer_item(id: &str) -> bool {
    id.starts_with("printer-")
        || matches!(
            id,
            "file-print" | "file-add-queue" | "view-queue" | "view-history"
        )
}

/// Settings… (⌘,): in the app menu on macOS, at the end of Edit elsewhere
/// (the GNOME / KDE convention is Edit → Preferences).
fn settings_item() -> MenuItem<State> {
    let item = MenuItem::new("Settings…", |s: &mut State, tx: &mut Tx| {
        if !typing(tx) {
            s.open_prefs()
        }
    })
    .id("app-settings");
    // No `.menu(...)` = the macOS app menu, after About.
    let item = if cfg!(target_os = "macos") {
        item
    } else {
        item.menu("Edit")
    };
    keyed(item, "mod+comma")
}

/// File → Open recent: the last projects, newest first.
fn recent_menu(s: &State) -> MenuItem<State> {
    let mut items: Vec<MenuItem<State>> = s
        .project
        .recent
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let path = p.clone();
            let title = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| p.display().to_string());
            MenuItem::with_action(title, move |s: &mut State, tx: &mut Tx| {
                if !typing(tx) {
                    crate::project::guard(s, tx, crate::project::After::OpenPath(path.clone()))
                }
            })
            .id(format!("file-recent-{i}"))
        })
        .collect();
    if items.is_empty() {
        items.push(
            MenuItem::new("No recent projects", |_: &mut State, _: &mut Tx| {})
                .id("file-recent-none")
                .enabled(false),
        );
    } else {
        items.push(MenuItem::separator());
        items.push(
            MenuItem::new("Clear menu", |s: &mut State, _: &mut Tx| {
                for p in s.project.recent.clone() {
                    s.project.forget(&p);
                }
            })
            .id("file-recent-clear"),
        );
    }
    MenuItem::submenu("Open recent", items)
        .id("file-recent")
        .menu("File")
}

/// View → Snap to: what a drag snaps to (each on or off, like Photoshop's
/// View › Snap To). Greyed while Snap is off.
fn snap_menu(s: &State) -> MenuItem<State> {
    let p = s.prefs.prefs.snap;
    type Flag = fn(&mut crate::snap::SnapPrefs) -> &mut bool;
    let rows: [(&str, &str, bool, Flag); 5] = [
        ("Smart guides", "guides", p.guides, |p| &mut p.guides),
        ("Item edges and centers", "items", p.items, |p| &mut p.items),
        ("Sheet edges and center", "sheet", p.sheet, |p| &mut p.sheet),
        ("Equal spacing", "spacing", p.spacing, |p| &mut p.spacing),
        ("Grid", "grid", p.grid, |p| &mut p.grid),
    ];
    let items: Vec<MenuItem<State>> = rows
        .into_iter()
        .map(|(title, id, on, flag)| {
            MenuItem::with_action(title, move |s: &mut State, tx: &mut Tx| {
                if !typing(tx) {
                    s.set_snap(|p| {
                        let b = flag(p);
                        *b = !*b;
                    });
                }
            })
            .id(format!("view-snap-{id}"))
            .checked(on)
            .enabled(p.enabled)
        })
        .collect();
    MenuItem::submenu("Snap to", items)
        .id("view-snap-to")
        .menu("View")
}

/// The queue panel is open on `tab` (View → Queue / History checkmarks).
fn queue_shown(s: &State, tab: crate::queue::Tab) -> bool {
    s.jobs.ui.open && s.jobs.ui.tab == tab
}

/// What the native menu shows that can change (checkmarks, recent projects).
pub fn signature(s: &State) -> Signature {
    (
        s.rulers,
        s.inch,
        s.project.embed,
        s.project.recent.clone(),
        s.prefs.prefs.snap,
        [
            queue_shown(s, crate::queue::Tab::Queue),
            queue_shown(s, crate::queue::Tab::History),
            s.printer_tools(),
        ],
    )
}

pub type Signature = (
    bool,
    bool,
    bool,
    Vec<std::path::PathBuf>,
    crate::snap::SnapPrefs,
    [bool; 3],
);

/// The app handle and the menu state last pushed to it.
type Installed = (AppHandle<State>, Signature);

thread_local! {
    /// The running app's handle, for refreshing native checkmarks.
    static HANDLE: RefCell<Option<Installed>> = const { RefCell::new(None) };
}

pub fn install(handle: AppHandle<State>, s: &State) {
    HANDLE.with(|h| *h.borrow_mut() = Some((handle, signature(s))));
}

/// Push changed checkmarks to the native menu bar.
pub fn refresh(s: &State) {
    HANDLE.with(|h| {
        if let Some((handle, sig)) = h.borrow_mut().as_mut()
            && *sig != signature(s)
        {
            *sig = signature(s);
            let _ = handle.set_menu(items(s, true));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menus_cover_the_spec() {
        let s = State::default();
        let all = items(&s, false);
        let titles: Vec<&str> = all.iter().map(|i| i.title()).collect();
        for t in [
            "New project",
            "Open project…",
            "Open recent",
            "Save project",
            "Save project as…",
            "Add artwork…",
            "Print sheet…",
            "Quit OpenDTF",
            "Undo",
            "Redo",
            "Duplicate",
            "Delete",
            "Select all",
            "Zoom in",
            "Zoom out",
            "Fit sheet",
            "Show rulers",
            "Show grid",
            "Snap",
            "Snap to",
            "Units: inches",
            "Start printer",
            "Nozzle check…",
            "Head cleaning…",
            "Load ink…",
            "Keyboard shortcuts",
            "About OpenDTF",
            "Getting started",
            "Settings…",
            "Queue",
            "History",
            "Export support bundle…",
            "Report a problem…",
        ] {
            assert!(titles.contains(&t), "missing {t}");
        }
        // Every key equivalent waits for the window's key handler first.
        assert!(
            all.iter()
                .filter(|i| i.key_equivalent_shortcut().is_some())
                .all(|i| i.is_keys_first())
        );
        // Native bars leave the AppKit-standard Edit items to the OS.
        let native = items(&s, true);
        assert!(!native.iter().any(|i| i.title() == "Undo"));
    }

    #[test]
    fn view_queue_and_history_toggle_the_panel() {
        use crate::queue::Tab;
        let mut s = State::default();
        s.toggle_queue_panel(Tab::Queue);
        assert!(queue_shown(&s, Tab::Queue));
        // History switches tabs; History again hides the panel.
        s.toggle_queue_panel(Tab::History);
        assert!(queue_shown(&s, Tab::History) && !queue_shown(&s, Tab::Queue));
        s.toggle_queue_panel(Tab::History);
        assert!(!s.jobs.ui.open);
        // The checkmarks are part of what refreshes the native menu.
        let closed = signature(&s);
        s.toggle_queue_panel(Tab::Queue);
        assert_ne!(signature(&s), closed);
    }
}
