//! Keyboard shortcuts (RIP / design-app conventions). ⌘ is Ctrl off macOS:
//! rune reports either as `Key::Command`. Nothing here fires while a text or
//! number field has focus, a menu is open, or a dialog is up.

use rune::{Key, KeyEvent, Tx};

use crate::{State, Tool};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Action {
    AddArtwork,
    NewProject,
    OpenProject,
    Save,
    SaveAs,
    Print,
    /// ⇧⌘P: add the sheet to the job queue.
    AddToQueue,
    /// ⌘E: File › Export… (files for other printers and vendors).
    Export,
    Undo,
    Redo,
    Duplicate,
    Delete,
    SelectAll,
    Escape,
    Nudge(f32, f32),
    ZoomIn,
    ZoomOut,
    Fit,
    FitSelection,
    /// ⌘Y: Image ↔ Print preview.
    TogglePreview,
    /// 1–7: a canvas preview (Image, Print, White, K, C, M, Y).
    Preview(usize),
    ActualSize,
    ToggleRulers,
    /// ⇧⌘; : View › Snap on or off.
    ToggleSnap,
    /// ⌘' : View › Show grid.
    ToggleGrid,
    Tool(Tool),
    SendBackward,
    BringForward,
    Shortcuts,
    /// Enter: apply the crop box.
    Confirm,
    /// Space pressed: the hand until it's released (see [`on_key_up`]).
    HoldHand,
    /// ⇧⌘J: show or hide the job queue (⇧⌘Q is macOS's Log Out).
    ShowQueue,
    /// ⇧⌘H: show or hide the print history.
    ShowHistory,
    /// `\`: Before ↔ After in the editing tools' compare.
    FlipCompare,
}

/// The shortcut sheet (Help → Keyboard shortcuts): keys as shown on macOS,
/// what they do. Kept next to [`action`] so the two can't drift (see tests).
pub const SHORTCUTS: [(&str, &str, &str); 44] = [
    ("File", "⌘N", "New project"),
    ("File", "⇧⌘O", "Open project"),
    ("File", "⌘S", "Save project"),
    ("File", "⇧⌘S", "Save project as"),
    ("File", "⌘O", "Add artwork"),
    ("File", "⌘P", "Print sheet"),
    ("File", "⇧⌘P", "Add the sheet to the queue"),
    ("File", "⌘E", "Export for other printers and vendors"),
    ("File", "⌘,", "Settings"),
    ("Edit", "⌘Z", "Undo"),
    ("Edit", "⇧⌘Z", "Redo"),
    ("Edit", "⌘D", "Duplicate"),
    ("Edit", "⌫ / Delete", "Delete selection"),
    ("Edit", "⌘A", "Select all"),
    ("Edit", "Esc", "Deselect / cancel tool"),
    ("Edit", "Enter", "Apply the crop"),
    ("Edit", "Arrows", "Nudge 1 px"),
    ("Edit", "⇧ + Arrows", "Nudge 10 px"),
    ("Edit", "⌘[ / ⌘]", "Send backward / bring forward"),
    ("View", "⌘= / ⌘−", "Zoom in / out"),
    ("View", "⌘0", "Fit the sheet"),
    ("View", "⌥⌘0", "Fit the selection"),
    ("View", "⌘1", "Zoom 100 %"),
    ("View", "⌘R", "Show / hide rulers"),
    ("View", "⌘'", "Show / hide the grid"),
    ("View", "⇧⌘;", "Snap on / off"),
    ("View", "⌘ + drag", "Move or resize without snapping"),
    ("View", "⌘Y", "Image ↔ print preview"),
    ("View", "1 – 7", "Image, Print, White, K, C, M, Y"),
    ("View", "\\", "Before ↔ after (editing tools)"),
    ("View", "⇧⌘J", "Show / hide the job queue"),
    ("View", "⇧⌘H", "Show / hide the print history"),
    ("View", "Space + drag", "Pan (any tool)"),
    (
        "View",
        "Middle drag / scroll",
        "Pan; pinch or Ctrl + scroll zooms",
    ),
    ("Tools", "V", "Select and move"),
    ("Tools", "H", "Hand (pan)"),
    ("Tools", "C", "Crop"),
    ("Tools", "A", "Adjust colors"),
    ("Tools", "B", "Remove background"),
    ("Tools", "W", "Magic wand"),
    ("Tools", "T", "Text"),
    ("Tools", "I", "Eyedropper"),
    ("Tools", "⌘K", "Halftone"),
    ("Help", "?", "Keyboard shortcuts"),
];

/// The shortcuts for printing, the queue and the history (left out of the
/// sheet, and doing nothing, while the printer tools are off).
pub fn is_printer_action(a: Action) -> bool {
    matches!(
        a,
        Action::Print | Action::AddToQueue | Action::ShowQueue | Action::ShowHistory
    )
}

/// Whether `a` may run in this mode: in design only the printer's
/// shortcuts are free (and do nothing).
pub fn allowed(s: &State, a: Action) -> bool {
    s.printer_tools() || !is_printer_action(a) || (a == Action::Print && s.desktop_print_only())
}

/// [`SHORTCUTS`] as the sheet shows them: without the printer's rows in
/// design-only mode.
pub fn shortcuts(printer_tools: bool) -> Vec<(&'static str, &'static str, &'static str)> {
    const PRINTER: [&str; 4] = [
        "Print sheet",
        "Add the sheet to the queue",
        "Show / hide the job queue",
        "Show / hide the print history",
    ];
    SHORTCUTS
        .iter()
        .copied()
        .filter(|r| printer_tools || !PRINTER.contains(&r.2))
        .collect()
}

/// One nudge step in canvas pixels (converted with the zoom).
pub const NUDGE_PX: f32 = 1.0;

/// The action a key press asks for, if any (no focus / state checks here).
pub fn action(ev: &KeyEvent) -> Option<Action> {
    let m = ev.mods;
    let step = if m.shift { 10.0 } else { NUDGE_PX };
    let plain = !(m.cmd || m.ctrl || m.alt || m.logo);
    Some(match &ev.key {
        Key::Command(c) => match (c.to_ascii_lowercase(), m.shift) {
            // ⌥⌘O (Ctrl+Alt+O) is not ⌘O: never Add artwork.
            ('o', false) if m.alt => return None,
            ('o', false) => Action::AddArtwork,
            ('o', true) => Action::OpenProject,
            ('n', false) => Action::NewProject,
            ('s', false) => Action::Save,
            ('s', true) => Action::SaveAs,
            ('p', false) => Action::Print,
            ('p', true) => Action::AddToQueue,
            ('e', false) => Action::Export,
            ('j', true) => Action::ShowQueue,
            ('h', true) => Action::ShowHistory,
            ('z', false) => Action::Undo,
            ('z', true) => Action::Redo,
            ('y', false) => Action::TogglePreview,
            ('d', false) => Action::Duplicate,
            ('a', false) => Action::SelectAll,
            ('=' | '+', _) => Action::ZoomIn,
            ('-' | '_', _) => Action::ZoomOut,
            ('0', false) if m.alt => Action::FitSelection,
            ('0', false) => Action::Fit,
            ('1', false) => Action::ActualSize,
            ('r', false) => Action::ToggleRulers,
            (';' | ':', true) => Action::ToggleSnap,
            ('\'', false) => Action::ToggleGrid,
            ('k', false) => Action::Tool(Tool::Halftone),
            ('[', false) => Action::SendBackward,
            (']', false) => Action::BringForward,
            _ => return None,
        },
        Key::Backspace | Key::Delete if plain => Action::Delete,
        Key::Escape => Action::Escape,
        Key::Enter if plain => Action::Confirm,
        Key::Text(t) if t == " " && plain => Action::HoldHand,
        Key::Left if !(m.cmd || m.ctrl || m.alt) => Action::Nudge(-step, 0.0),
        Key::Right if !(m.cmd || m.ctrl || m.alt) => Action::Nudge(step, 0.0),
        Key::Up if !(m.cmd || m.ctrl || m.alt) => Action::Nudge(0.0, -step),
        Key::Down if !(m.cmd || m.ctrl || m.alt) => Action::Nudge(0.0, step),
        Key::Text(t) if plain || (m.shift && t == "?") => match t.as_str() {
            "v" | "V" => Action::Tool(Tool::Select),
            "h" | "H" => Action::Tool(Tool::Pan),
            "c" | "C" => Action::Tool(Tool::Crop),
            "a" | "A" => Action::Tool(Tool::Adjust),
            "b" | "B" => Action::Tool(Tool::RemoveBg),
            "w" | "W" => Action::Tool(Tool::Wand),
            "t" | "T" => Action::Tool(Tool::Text),
            "i" | "I" => Action::Tool(Tool::Eyedropper),
            "?" => Action::Shortcuts,
            "\\" => Action::FlipCompare,
            d @ ("1" | "2" | "3" | "4" | "5" | "6" | "7") => {
                Action::Preview(d.parse::<usize>().unwrap_or(1) - 1)
            }
            _ => return None,
        },
        _ => return None,
    })
}

/// Whether shortcuts may run now: no field typing, no open menu or dialog,
/// no drag in progress.
pub fn may_run(s: &State, text_focused: bool) -> bool {
    !text_focused && s.open.is_none() && s.gesture.is_none() && !s.modal_open()
}

/// The window's key handler: run the shortcut, true if the key was used.
pub fn on_key(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    // Esc closes the help sheets even though they're modal.
    if ev.key == Key::Escape && s.help.is_some() {
        s.help = None;
        return true;
    }
    if !may_run(s, tx.text_focused()) || s.menubar.is_open() {
        return false;
    }
    // Typing into text on the canvas: keys go to the text, so tool letters
    // and Delete don't fire.
    if s.text_editing.is_some() && canvas_text_key(s, ev, tx) {
        return true;
    }
    let Some(a) = action(ev) else { return false };
    run(s, a, tx)
}

/// A key while text is edited on the canvas; true if the text took it.
/// ⌘/Ctrl shortcuts other than select all, copy, cut and paste end the
/// editing first and then run as usual.
pub fn canvas_text_key(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    use crate::textedit::Edit;
    let m = ev.mods;
    let extend = m.shift;
    let e = match &ev.key {
        Key::Escape => {
            s.commit_text_edit();
            return true;
        }
        Key::Enter => Edit::Newline,
        Key::Backspace => Edit::Backspace,
        Key::Delete => Edit::Delete,
        // ⌘ + arrows jump to the line's (or text's) ends, as on macOS.
        Key::Left if m.cmd => Edit::Home { extend },
        Key::Right if m.cmd => Edit::End { extend },
        Key::Left => Edit::Left { extend },
        Key::Right => Edit::Right { extend },
        Key::Up => Edit::Up { extend },
        Key::Down => Edit::Down { extend },
        Key::Home => Edit::Home { extend },
        Key::End => Edit::End { extend },
        Key::Tab => return true,
        Key::Command(c) => match c.to_ascii_lowercase() {
            'a' => Edit::SelectAll,
            'c' => {
                if let Some(t) = s.text_selection() {
                    tx.copy(t);
                }
                return true;
            }
            'x' => {
                if let Some(t) = s.text_selection() {
                    tx.copy(t);
                    s.text_key(Edit::Backspace);
                }
                return true;
            }
            'v' => {
                tx.request_paste();
                return true;
            }
            _ => {
                s.commit_text_edit();
                return false;
            }
        },
        Key::Text(t) if !(m.ctrl || m.logo) => Edit::Insert(t.clone()),
        _ => return false,
    };
    s.text_key(e);
    true
}

/// Run an action (from a key or a menu). True if it did something.
pub fn run(s: &mut State, a: Action, tx: &mut Tx) -> bool {
    if !allowed(s, a) {
        return false;
    }
    match a {
        Action::AddArtwork => crate::view::open_dialog(tx),
        Action::NewProject => crate::project::guard(s, tx, crate::project::After::New),
        Action::OpenProject => crate::project::guard(s, tx, crate::project::After::Open),
        Action::Save => crate::project::save_then(s, tx, None),
        Action::SaveAs => crate::project::save_as_dialog(s, tx, None),
        Action::Print => s.request_print(),
        Action::AddToQueue => s.add_to_queue(),
        Action::Export => {
            if s.items.is_empty() {
                return false;
            }
            s.open_export();
        }
        Action::Undo => return s.undo(),
        Action::Redo => return s.redo(),
        Action::Duplicate => {
            if !s.has_selection() {
                return false;
            }
            s.duplicate_selection();
        }
        Action::Delete => {
            if !s.has_selection() {
                return false;
            }
            s.remove_selection();
        }
        Action::SelectAll => s.select_all(),
        Action::Escape => s.escape(),
        Action::Nudge(dx, dy) => {
            if !s.has_selection() {
                return false;
            }
            s.nudge(dx / s.zoom, dy / s.zoom);
        }
        Action::ZoomIn => s.zoom_by(1.25),
        Action::ZoomOut => s.zoom_by(1.0 / 1.25),
        Action::Fit => s.zoom_fit(),
        Action::FitSelection => s.zoom_fit_selection(),
        Action::TogglePreview => s.toggle_print_preview(),
        Action::Preview(i) => s.set_preview(i),
        Action::ActualSize => s.actual_size(),
        Action::ToggleRulers => s.rulers = !s.rulers,
        Action::ToggleSnap => {
            s.set_snap(|p| p.enabled = !p.enabled);
            s.message = Some(if s.prefs.prefs.snap.enabled {
                "Snap on.".into()
            } else {
                "Snap off.".into()
            });
        }
        Action::ToggleGrid => s.set_snap(|p| p.show_grid = !p.show_grid),
        Action::Tool(t) => s.set_tool(t),
        Action::SendBackward => return s.restack(-1),
        Action::BringForward => return s.restack(1),
        Action::Shortcuts => s.help = Some(crate::Help::Shortcuts),
        Action::Confirm => {
            if s.tool != Tool::Crop || s.crop == crate::FULL {
                return false;
            }
            s.apply_crop();
        }
        // Key repeat sends more presses while it's held: same state.
        Action::HoldHand => s.space_hand = true,
        Action::ShowQueue => s.toggle_queue_panel(crate::queue::Tab::Queue),
        Action::ShowHistory => s.toggle_queue_panel(crate::queue::Tab::History),
        Action::FlipCompare => return s.flip_compare(),
    }
    true
}

/// Key releases (on the window root, so it hears them wherever focus is):
/// letting go of Space returns to the tool in use before it. A pan drag
/// still in progress carries on until the button comes up.
pub fn on_key_up(s: &mut State, ev: &KeyEvent) -> bool {
    if s.space_hand && matches!(&ev.key, Key::Text(t) if t == " ") {
        s.space_hand = false;
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::Mods;

    fn ev(key: Key, f: impl FnOnce(&mut Mods)) -> KeyEvent {
        let mut mods = Mods::default();
        f(&mut mods);
        KeyEvent { key, mods }
    }
    fn cmd(c: char) -> KeyEvent {
        ev(Key::Command(c), |m| m.cmd = true)
    }
    fn txt(t: &str) -> KeyEvent {
        ev(Key::Text(t.into()), |_| {})
    }

    #[test]
    fn every_listed_shortcut_maps_to_an_action() {
        let cases = [
            (cmd('o'), Action::AddArtwork),
            (cmd('n'), Action::NewProject),
            (cmd('s'), Action::Save),
            (
                ev(Key::Command('O'), |m| {
                    m.cmd = true;
                    m.shift = true
                }),
                Action::OpenProject,
            ),
            (
                ev(Key::Command('s'), |m| {
                    m.cmd = true;
                    m.shift = true
                }),
                Action::SaveAs,
            ),
            (cmd('p'), Action::Print),
            (
                ev(Key::Command('P'), |m| {
                    m.cmd = true;
                    m.shift = true
                }),
                Action::AddToQueue,
            ),
            (cmd('z'), Action::Undo),
            (
                ev(Key::Command('z'), |m| {
                    m.cmd = true;
                    m.shift = true
                }),
                Action::Redo,
            ),
            (cmd('d'), Action::Duplicate),
            (ev(Key::Backspace, |_| {}), Action::Delete),
            (ev(Key::Delete, |_| {}), Action::Delete),
            (cmd('a'), Action::SelectAll),
            (ev(Key::Escape, |_| {}), Action::Escape),
            (ev(Key::Left, |_| {}), Action::Nudge(-1.0, 0.0)),
            (ev(Key::Down, |m| m.shift = true), Action::Nudge(0.0, 10.0)),
            (cmd('='), Action::ZoomIn),
            (cmd('-'), Action::ZoomOut),
            (cmd('0'), Action::Fit),
            (
                ev(Key::Command('0'), |m| {
                    m.cmd = true;
                    m.alt = true
                }),
                Action::FitSelection,
            ),
            (cmd('1'), Action::ActualSize),
            (cmd('r'), Action::ToggleRulers),
            (cmd('\''), Action::ToggleGrid),
            (
                ev(Key::Command(';'), |m| {
                    m.cmd = true;
                    m.shift = true
                }),
                Action::ToggleSnap,
            ),
            (cmd('y'), Action::TogglePreview),
            (txt("1"), Action::Preview(0)),
            (txt("2"), Action::Preview(1)),
            (txt("7"), Action::Preview(6)),
            (txt(" "), Action::HoldHand),
            (txt("\\"), Action::FlipCompare),
            (txt("v"), Action::Tool(Tool::Select)),
            (txt("h"), Action::Tool(Tool::Pan)),
            (txt("c"), Action::Tool(Tool::Crop)),
            (txt("a"), Action::Tool(Tool::Adjust)),
            (txt("b"), Action::Tool(Tool::RemoveBg)),
            (txt("w"), Action::Tool(Tool::Wand)),
            (txt("t"), Action::Tool(Tool::Text)),
            (txt("i"), Action::Tool(Tool::Eyedropper)),
            (cmd('k'), Action::Tool(Tool::Halftone)),
            (cmd('['), Action::SendBackward),
            (cmd(']'), Action::BringForward),
            (
                ev(Key::Command('J'), |m| {
                    m.cmd = true;
                    m.shift = true
                }),
                Action::ShowQueue,
            ),
            (
                ev(Key::Command('H'), |m| {
                    m.cmd = true;
                    m.shift = true
                }),
                Action::ShowHistory,
            ),
            (
                ev(Key::Text("?".into()), |m| m.shift = true),
                Action::Shortcuts,
            ),
        ];
        for (e, want) in cases {
            assert_eq!(action(&e), Some(want), "{e:?}");
        }
        // Chords that aren't ours pass through.
        assert_eq!(action(&cmd('q')), None);
        // ⌥⌘O / Ctrl+Alt+O don't fall through to ⌘O (Add artwork).
        assert_eq!(
            action(&ev(Key::Command('o'), |m| {
                m.cmd = true;
                m.alt = true
            })),
            None
        );
        assert_eq!(
            action(&ev(Key::Command('o'), |m| {
                m.ctrl = true;
                m.alt = true
            })),
            None
        );
        assert_eq!(action(&ev(Key::Text("v".into()), |m| m.alt = true)), None);
        assert_eq!(action(&ev(Key::Backspace, |m| m.cmd = true)), None);
        assert_eq!(action(&ev(Key::Text(" ".into()), |m| m.cmd = true)), None);
    }

    #[test]
    fn space_holds_the_hand_until_released() {
        let mut s = State::default();
        s.set_tool(Tool::Crop);
        assert!(!s.hand_active());
        // Press (and key repeat): the hand, tool untouched.
        s.space_hand = true;
        assert!(s.hand_active());
        assert_eq!(s.shown_tool(), Tool::Pan);
        assert_eq!(s.tool, Tool::Crop);
        // Other keys' releases don't end it; Space's does.
        assert!(!on_key_up(&mut s, &txt("h")));
        assert!(s.hand_active());
        assert!(on_key_up(&mut s, &txt(" ")));
        assert!(!s.hand_active());
        assert_eq!(s.shown_tool(), Tool::Crop);
        // A release with no hold is left for others.
        assert!(!on_key_up(&mut s, &txt(" ")));
    }

    #[test]
    fn shortcuts_never_fire_while_typing_or_in_a_menu() {
        let mut s = State::default();
        assert!(may_run(&s, false));
        assert!(
            !may_run(&s, true),
            "a focused text/number field keeps its keys"
        );
        s.open = Some("roll");
        assert!(!may_run(&s, false), "an open select menu keeps its keys");
        s.open = None;
        s.help = Some(crate::Help::About);
        assert!(!may_run(&s, false), "a dialog is up");
    }
}
