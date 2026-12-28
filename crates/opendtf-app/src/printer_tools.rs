//! Settings › General › Printer tools ("I print on a Lancelot M1630 or M1630 Pro"), View ›
//! Show printer tools and the first launch's "Welcome to OpenDTF".
//!
//! Off is design and export only: the printer menus, status, Print sheet,
//! the queue and the Printer settings pages are hidden, every printer
//! command refuses, and the printer service thread ([`crate::device`]) never
//! runs, so OpenDTF never opens USB. The printer settings stay saved.
//!
//! Turning it on starts the service at once (as at launch). Turning it off
//! is only allowed while nothing runs on the printer (no job, maintenance,
//! move, start-up or driver switch, no queued job printing); the service
//! then lets go of the printer between two of its steps and ends, exactly
//! as quitting the app leaves an idle printer (nothing is sent to it).

use crate::{PrintFlow, State, device, print};

/// What a printer command says while the printer tools are off.
pub const OFF: &str =
    "The printer tools are off. Turn them on in Settings › General › Printer tools to print.";

impl State {
    /// Settings › General › Printer tools is on (the printer menus, status and
    /// service).
    pub fn printer_tools(&self) -> bool {
        self.prefs.prefs.printer_tools
    }

    /// A printer command while the printer tools are off: say so and refuse
    /// (`true`).
    pub fn refuse_printer_off(&mut self) -> bool {
        if !self.printer_tools() {
            self.message = Some(OFF.into());
            return true;
        }
        if let Some(m) = self.driver_blocked() {
            self.message = Some(m.into());
            return true;
        }
        self.refuse_no_model()
    }

    /// Printing, maintenance and moves wait until the user has said which
    /// printer this is: refuse with a message and ask again.
    pub fn refuse_no_model(&mut self) -> bool {
        if let Some(m) = self.prefs.prefs.printer_model {
            if !self.needs_confirm(m) {
                return false;
            }
            // A loaded profile, not yet confirmed: ask first.
            self.profile_confirm_open = true;
            self.message = Some(format!(
                "{} is an Alpha profile from a file: confirm before it moves the printer.",
                m.label()
            ));
            return true;
        }
        self.message =
            Some("Choose which printer this is first (Settings › Printers › M1630).".into());
        self.model_ask_dismissed = false;
        true
    }

    /// Start the printer service thread, if the printer tools are on, the
    /// first launch's question is answered and it isn't running yet. Never
    /// in a headless render, and never more than one.
    pub fn start_printer_service(&mut self) {
        if !self.printer_tools() || self.welcome.is_some() || crate::headless() {
            return;
        }
        if let Ok(mut d) = self.device.lock() {
            d.margin_mm = self.print.margin_mm;
            d.keep_alive = self.prefs.prefs.keep_alive;
            d.manual_cutter = self.prefs.prefs.manual_cutter;
            d.fast_startup = self.prefs.prefs.fast_startup;
            d.white_ink = self.prefs.prefs.white_ink.timing();
            if !d.alive {
                d.name = self.usb.clone();
                d.link = self.link.clone();
            }
        }
        if device::start(&self.device) != device::Started::Spawn {
            return;
        }
        self.spawn_printer_service();
    }

    #[cfg(not(test))]
    fn spawn_printer_service(&mut self) {
        match self.waker.clone() {
            Some(w) => device::spawn(self.device.clone(), w),
            // Before the app's setup: it starts the service then.
            None => {
                if let Ok(mut d) = self.device.lock() {
                    d.alive = false;
                }
            }
        }
    }

    /// Tests count the starts and never run the real service (it would
    /// look for the printer on USB).
    #[cfg(test)]
    fn spawn_printer_service(&mut self) {
        // The real one, named but never run.
        let _real: fn(device::Handle, rune::Waker) = device::spawn;
        self.service_spawns += 1;
    }

    /// Why the printer tools can't be turned off now, if they can't:
    /// something runs on the printer or is about to.
    pub fn printer_off_blocker(&self) -> Option<&'static str> {
        if self.print_flow.printing().is_some() || self.jobs.active.is_some() {
            return Some(
                "A job is printing. Turn the printer tools off after it has finished \
                 (or stop it first).",
            );
        }
        if self.print_flow.maintaining().is_some()
            || self.print_flow.manual().is_some()
            || self.hold.is_some()
            || print::busy()
        {
            return Some(
                "The printer is busy (cleaning, moving or another job). Turn the printer tools \
                 off when it has finished.",
            );
        }
        if device::starting() || matches!(self.link, device::Link::Starting { .. }) {
            return Some(
                "The printer is starting up. Turn the printer tools off when it is ready.",
            );
        }
        if self.device.lock().is_ok_and(|d| d.hands_off) {
            return Some(
                "The printer's driver is being switched. Turn the printer tools off when it \
                 has finished.",
            );
        }
        if !matches!(self.print_flow, PrintFlow::Idle) {
            return Some("Close the print dialog first.");
        }
        None
    }

    /// Settings › General › Printer tools, View › Show printer tools: on starts the
    /// printer service; off is refused (with a message) while the printer
    /// is busy, else the service stops cleanly. True if it changed.
    pub fn set_printer_tools(&mut self, on: bool) -> bool {
        if on == self.printer_tools() {
            return false;
        }
        if on {
            self.set_prefs(|p| p.printer_tools = true);
            if !crate::headless() {
                self.scan_usb();
            }
            self.start_printer_service();
            self.message =
                Some("Printer tools on: OpenDTF is looking for your M1630 or M1630 Pro.".into());
            return true;
        }
        if let Some(why) = self.printer_off_blocker() {
            self.message = Some(why.into());
            return false;
        }
        self.set_prefs(|p| p.printer_tools = false);
        // The queue doesn't start anything later on its own when the tools
        // come back: it waits to be started again.
        if self.jobs.armed {
            self.jobs.pause();
            self.jobs.save();
        }
        device::stop(&self.device);
        self.usb = None;
        self.link = device::Link::Absent;
        // The printer's panels and dialogs close.
        self.jog_open = false;
        self.maint_open = false;
        self.cancel_confirm = false;
        self.jobs.ui.open = false;
        self.jobs.ui.add_menu = false;
        self.lpi.open = false;
        if self.prefs.page.is_printer() {
            self.prefs_open_page(crate::prefs::Page::PrinterTools);
        }
        self.message = Some(
            "Printer tools off: OpenDTF is for design and export only. Your printer settings \
             are kept."
                .into(),
        );
        true
    }

    /// The first launch's Continue: save the choices (printer tools, the
    /// printer model, automatic updates) and, with a printer, start the
    /// printer service. A printer picked here is the model, so "Which
    /// printer is this?" isn't asked again; "No printer" leaves it unset.
    pub fn answer_welcome(&mut self) {
        let Some(yes) = self.welcome.take() else {
            return;
        };
        crate::support::info(if yes {
            format!("welcome: {}", self.welcome_model.label())
        } else {
            "welcome: no printer".to_string()
        });
        let updates = self.welcome_updates;
        self.set_prefs(|p| {
            p.printer_tools = yes;
            p.auto_install = updates;
        });
        if yes {
            self.set_printer_model(self.welcome_model);
            if !crate::headless() {
                self.scan_usb();
            }
            self.start_printer_service();
        }
    }

    /// Esc or the close button on the welcome: the printer tools stay on but
    /// no printer is chosen, so "Which printer is this?" asks when one
    /// connects. Nothing moves before that.
    pub fn close_welcome(&mut self) {
        if self.welcome.take().is_none() {
            return;
        }
        crate::support::info("welcome: closed without choosing");
        let updates = self.welcome_updates;
        self.set_prefs(|p| {
            p.printer_tools = true;
            p.auto_install = updates;
            p.printer_model = None;
        });
        if !crate::headless() {
            self.scan_usb();
        }
        self.start_printer_service();
    }

    /// Linux: the udev rule that lets you open the printer without sudo is
    /// installed (the .deb, the AppImage's install.sh or by hand).
    pub fn udev_rule_installed() -> bool {
        UDEV_RULE_PATHS
            .iter()
            .any(|p| std::path::Path::new(p).is_file())
    }
}

/// Where the Linux packages put the printer's udev rule.
pub const UDEV_RULE_PATHS: [&str; 4] = [
    "/etc/udev/rules.d/70-opendtf.rules",
    "/usr/lib/udev/rules.d/70-opendtf.rules",
    "/lib/udev/rules.d/70-opendtf.rules",
    "/usr/local/lib/udev/rules.d/70-opendtf.rules",
];

/// The command that installs the udev rule (the app can't: it needs root).
pub const UDEV_COMMAND: &str = "echo 'SUBSYSTEM==\"usb\", ATTR{idVendor}==\"04b4\", \
ATTR{idProduct}==\"00f1\", TAG+=\"uaccess\", MODE=\"0660\", GROUP=\"plugdev\"' | sudo tee \
/etc/udev/rules.d/70-opendtf.rules && sudo udevadm control --reload && sudo udevadm trigger";

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use rune::{Env, Runtime};

    use super::*;
    use crate::keys::{self, Action};
    use crate::prefs::Page;
    use crate::{Item, Tool};

    /// A sheet with one design (rendered), the printer tools as `on`.
    fn sheet(on: bool) -> State {
        let mut s = State::default();
        let img = image::RgbaImage::from_fn(120, 80, |x, y| {
            image::Rgba([(x * 2) as u8, (y * 3) as u8, 90, 255])
        });
        let mut it = Item::new("badge.png", img, 40.0);
        it.x_mm = 5.0;
        it.y_mm = 5.0;
        s.items.push(it);
        crate::scenes::render_all_now(&mut s);
        s.prefs.prefs.printer_tools = on;
        s
    }

    /// The sheet with the Halftone & knockout panel open on its design.
    fn halftone_sheet(on: bool) -> State {
        let mut s = sheet(on);
        s.tool = Tool::Halftone;
        s.preview_folded = true;
        s.select(Some(0));
        s
    }

    fn app(s: State) -> Runtime<State> {
        let mut rt = Runtime::new(s, crate::view::view, (1440.0, 900.0), Env::new(true, 1.0));
        settle(&mut rt);
        rt
    }

    /// Draw again (the state may have been changed directly) and let the
    /// transitions finish.
    fn settle(rt: &mut Runtime<State>) {
        rt.invalidate();
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
    }

    fn keys_shown(rt: &Runtime<State>) -> Vec<String> {
        rt.elements()
            .into_iter()
            .filter(|e| !e.exiting)
            .filter_map(|e| e.key)
            .collect()
    }

    fn has(rt: &Runtime<State>, key: &str) -> bool {
        keys_shown(rt).iter().any(|k| k == key)
    }

    /// Everything the window shows: texts, labels and keys.
    fn words(rt: &Runtime<State>) -> Vec<String> {
        rt.elements()
            .into_iter()
            .filter(|e| !e.exiting)
            .flat_map(|e| [e.text, e.label, e.accessible_name])
            .flatten()
            .collect()
    }

    fn click(rt: &mut Runtime<State>, key: &str) {
        let r = rt
            .elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("no {key}"))
            .rect;
        let (x, y) = (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        settle(rt);
    }

    /// Texts that only belong to the printer's commands and status.
    const PRINTER_WORDS: [&str; 25] = [
        "Print sheet",
        "Print sheet…",
        "Print options",
        "Add sheet to queue",
        "Start printer",
        "Nozzle check",
        "Nozzle check…",
        "Head cleaning…",
        "Power flush…",
        "Load ink…",
        "Print LPI test sheet…",
        "Carriage & film…",
        "Home & cap",
        "Pause printing",
        "Cancel printing…",
        "Printer not connected",
        "No printer",
        "Queue",
        // Print-only settings (Output, Ink volume, White, Color, Media).
        "Mirror for transfer",
        "Automatic cutter",
        "Print white underbase",
        "Print speed",
        "Start margin",
        "Printable width",
        "Print defaults",
    ];

    /// Element keys of the printer's controls and status.
    const PRINTER_KEYS: [&str; 30] = [
        "printer-menu",
        "printer-group",
        "print",
        "print-more",
        "print-group",
        "status-printer",
        "queue-chip",
        "queue-panel",
        "queue-safety",
        "startup-banner",
        "ht-lpi-test",
        "menubar-menu-Printer",
        "lpi-test",
        "jog-menu",
        // Print-only settings: the Ink volume, White, Color and Output
        // sections and their controls, the printable width, the halftone
        // panel's white note, Settings' start margin and Print defaults.
        "sec-1",
        "sec-2",
        "sec-3",
        "sec-4",
        "mirror",
        "margin",
        "feather",
        "direction",
        "speed",
        "auto-cut",
        "ink-total",
        "media-printable",
        "ht-white-info",
        "ht-white-link",
        "prefs-start-margin",
        "prefs-page-print-defaults",
    ];

    /// A tall window with every right-panel section open (and the preview
    /// folded), so the whole inspector is laid out.
    fn inspector_app(on: bool) -> Runtime<State> {
        let mut s = sheet(on);
        s.collapsed = [false; 6];
        s.preview_folded = true;
        let mut rt = Runtime::new(s, crate::view::view, (1440.0, 3200.0), Env::new(true, 1.0));
        settle(&mut rt);
        rt
    }

    /// 1.12.1: the print start is set only in Settings (Print start from
    /// home): the right panel has no Start margin slider; its help gives the
    /// canvas's printable width (film − both film guards, capped by the
    /// reach), 12.02 in for a stock Pro on a 13 in film, without "Colorbox".
    #[test]
    fn the_print_start_lives_in_settings_with_the_canvas_printable_width() {
        let rt = inspector_app(true);
        let shown = keys_shown(&rt);
        assert!(
            shown.iter().any(|k| k == "mirror"),
            "Mirror for transfer stays"
        );
        assert!(
            !shown.iter().any(|k| k == "margin"),
            "no Start margin slider"
        );
        assert!(!words(&rt).iter().any(|w| w == "Start margin"));
        let mut s = sheet(true);
        s.open_prefs();
        s.prefs.page = crate::prefs::Page::Calibration;
        let want = s.usable_at(s.prefs.prefs.margin_mm, 13_900);
        // Both stock guards, 12.5 mm each.
        assert!((want - (330.2 - 12.5 - 12.5)).abs() < 0.01, "{want}");
        assert!((s.roll_mm - want).abs() < 0.01, "the canvas's width");
        let mut rt = Runtime::new(s, crate::view::view, (1440.0, 3200.0), Env::new(true, 1.0));
        settle(&mut rt);
        let help = words(&rt)
            .into_iter()
            .find(|w| w.starts_with("Where printing begins"))
            .expect("the Print start from home help");
        assert!(help.contains("printable width 12.02 in"), "{help}");
        assert!(!help.contains("Colorbox"), "{help}");
    }

    fn rt_printable(rt: &Runtime<State>) -> f32 {
        rt.state.printable_mm()
    }

    fn assert_no_printer(rt: &Runtime<State>, place: &str) {
        let shown = keys_shown(rt);
        for k in PRINTER_KEYS {
            assert!(!shown.iter().any(|s| s == k), "{place}: {k} is shown");
        }
        let w = words(rt);
        for t in PRINTER_WORDS {
            assert!(!w.iter().any(|s| s == t), "{place}: {t:?} is shown");
        }
    }

    #[test]
    fn design_only_never_starts_the_printer_service() {
        let mut s = sheet(false);
        s.start_printer_service();
        s.start_printer_service();
        assert_eq!(s.service_spawns, 0);
        assert!(!s.device.lock().unwrap().alive);
        // An unanswered first launch waits too.
        let mut s = sheet(true);
        s.welcome = Some(true);
        s.start_printer_service();
        assert_eq!(s.service_spawns, 0, "not before Continue");
        // "No, I only design and export".
        s.welcome = Some(false);
        s.answer_welcome();
        assert!(!s.printer_tools());
        assert_eq!(s.service_spawns, 0);
        // A printer: started once.
        let mut s = sheet(true);
        s.welcome = Some(true);
        s.answer_welcome();
        assert_eq!(s.service_spawns, 1);
    }

    /// What the window shows names the chosen model, never the USB series
    /// name, and never claims the original M1630 was tested.
    #[test]
    fn shown_names_follow_the_model_and_the_original_claims_no_testing() {
        use opendtf_protocol::model::PrinterModel;
        for m in PrinterModel::ALL {
            let mut s = sheet(true);
            s.usb = Some(crate::device::SERIES_NAME.into());
            s.link = device::Link::Ready;
            s.set_printer_model(m);
            let mut rt = app(s);
            let check = |rt: &Runtime<State>, what: &str| {
                for w in words(rt) {
                    assert!(!w.contains(crate::device::SERIES_NAME), "{what}: {w}");
                    assert!(
                        !w.to_lowercase().contains("tested on a user"),
                        "{what}: {w}"
                    );
                }
            };
            check(&rt, "main window");
            assert!(
                words(&rt)
                    .iter()
                    .any(|w| w.contains(&format!("{} · Ready", m.label()))),
                "status bar names {}",
                m.label()
            );
            rt.state.open_prefs();
            rt.state.prefs_open_page(Page::Connection);
            settle(&mut rt);
            check(&rt, "Connection");
            rt.state.prefs_open_page(Page::PrinterTools);
            settle(&mut rt);
            check(&rt, "Printer tools");
        }
        // The "Which printer is this?" cards and the support bundle too.
        let mut s = sheet(true);
        s.prefs.prefs.printer_model = None;
        s.usb = Some(crate::device::SERIES_NAME.into());
        let rt = app(s);
        assert!(rt.state.model_ask_open());
        for w in words(&rt) {
            assert!(!w.to_lowercase().contains("tested on a user"), "{w}");
        }
    }

    /// Esc or the close button on the welcome chooses no printer: the tools
    /// stay on and "Which printer is this?" asks once one connects.
    #[test]
    fn closing_the_welcome_chooses_no_printer() {
        let mut s = State::new();
        s.welcome = Some(true);
        s.close_welcome();
        assert_eq!(s.welcome, None);
        assert!(s.printer_tools());
        assert_eq!(s.prefs.prefs.printer_model, None);
        s.usb = Some(crate::device::SERIES_NAME.to_string());
        assert!(s.model_ask_open(), "asked when the printer connects");
    }

    /// The welcome's three cards: a printer turns the printer tools on and
    /// sets the model (so "Which printer is this?" never follows); "No
    /// printer" turns them off and leaves the model unset.
    #[test]
    fn the_welcome_sets_the_printer_tools_and_the_model_in_one_step() {
        use crate::view_printer_tools::WelcomeCard;
        use opendtf_protocol::model::PrinterModel;
        let fresh = || {
            let mut s = State::default();
            s.prefs.prefs.printer_model = None;
            s.prefs.prefs.printer_tools = false;
            s.welcome = Some(true);
            s
        };
        // M1630 Pro, the default card.
        let mut s = fresh();
        assert_eq!(
            s.welcome_card(),
            Some(WelcomeCard::Printer(PrinterModel::Pro))
        );
        s.answer_welcome();
        assert!(s.printer_tools());
        assert_eq!(s.prefs.prefs.printer_model, Some(PrinterModel::Pro));
        s.usb = Some(crate::device::SERIES_NAME.into());
        assert!(!s.model_ask_open(), "never asked again");
        assert!((s.prefs.prefs.margin_mm - 105.0).abs() < 0.01);
        // M1630: its own print start, no cutter.
        let mut s = fresh();
        s.welcome_choose(WelcomeCard::Printer(PrinterModel::Original));
        assert_eq!(s.welcome, Some(true));
        s.answer_welcome();
        assert!(s.printer_tools());
        assert_eq!(s.prefs.prefs.printer_model, Some(PrinterModel::Original));
        assert!((s.prefs.prefs.margin_mm - 92.0).abs() < 0.01);
        assert!(!s.prefs.prefs.manual_cutter);
        s.usb = Some(crate::device::SERIES_NAME.into());
        assert!(!s.model_ask_open(), "never asked again");
        // No printer: tools off, no model, nothing asked.
        let mut s = fresh();
        s.welcome_choose(WelcomeCard::NoPrinter);
        assert_eq!(s.welcome, Some(false));
        s.answer_welcome();
        assert!(!s.printer_tools());
        assert_eq!(s.prefs.prefs.printer_model, None);
        s.usb = Some(crate::device::SERIES_NAME.into());
        assert!(!s.model_ask_open(), "no printer tools: never asked");
        // Arrow keys walk the cards and stop at the ends.
        let mut s = fresh();
        s.welcome_step(-1);
        assert_eq!(
            s.welcome_card(),
            Some(WelcomeCard::Printer(PrinterModel::Pro))
        );
        s.welcome_step(1);
        assert_eq!(
            s.welcome_card(),
            Some(WelcomeCard::Printer(PrinterModel::Original))
        );
        s.welcome_step(1);
        s.welcome_step(1);
        assert_eq!(s.welcome_card(), Some(WelcomeCard::NoPrinter));
        // Printer tools turned on later in Settings with no model: asked
        // when a printer connects.
        let mut s = fresh();
        s.welcome_choose(WelcomeCard::NoPrinter);
        s.answer_welcome();
        s.set_printer_tools(true);
        s.usb = Some(crate::device::SERIES_NAME.into());
        assert!(s.model_ask_open());
    }

    #[test]
    fn turning_the_printer_tools_on_starts_the_service_exactly_once() {
        let mut s = sheet(false);
        assert!(s.set_printer_tools(true));
        assert!(s.printer_tools());
        assert_eq!(s.service_spawns, 1);
        assert!(s.device.lock().unwrap().alive);
        // Again (a second toggle, the launch's own start): still one.
        assert!(!s.set_printer_tools(true));
        s.start_printer_service();
        assert_eq!(s.service_spawns, 1);
        // Off and on before the thread has ended: the same thread goes on.
        assert!(s.set_printer_tools(false));
        assert!(s.device.lock().unwrap().stop);
        assert!(s.set_printer_tools(true));
        assert!(!s.device.lock().unwrap().stop);
        assert_eq!(s.service_spawns, 1, "never two");
        // Off, the thread ended (as the service does), on: a new one.
        assert!(s.set_printer_tools(false));
        {
            let mut d = s.device.lock().unwrap();
            d.alive = false;
            d.stop = false;
        }
        assert!(s.set_printer_tools(true));
        assert_eq!(s.service_spawns, 2);
        // The View menu mirrors the setting.
        let check = |s: &State| {
            crate::menus::items(s, false)
                .into_iter()
                .find(|i| i.item_id() == "view-printer-tools")
                .map(|i| i.is_checked())
        };
        assert_eq!(check(&s), Some(true));
        s.set_printer_tools(false);
        assert_eq!(check(&s), Some(false));
    }

    /// Design only, everywhere: menus, toolbar, status bar, the Settings
    /// sidebar and pages, the queue, the halftone panel, the shortcuts and
    /// every printer command. Nothing printer-related is shown and nothing
    /// reaches the printer.
    #[test]
    fn design_only_shows_no_printer_tools_and_refuses_printer_commands() {
        let mut s = sheet(false);
        // Leftovers from printing earlier: a waiting, started queue.
        s.prefs.prefs.printer_tools = true;
        s.link = device::Link::Ready;
        s.add_to_queue();
        s.jobs.ui.open = true;
        s.prefs.prefs.printer_tools = false;
        s.link = device::Link::Absent;
        assert_eq!(s.jobs.jobs.len(), 1);

        // Menus: no Printer menu, no print, queue or history items, and no
        // key equivalent for them.
        let items = crate::menus::items(&s, false);
        for i in &items {
            assert!(
                !crate::menus::is_printer_item(i.item_id()),
                "{}",
                i.item_id()
            );
            assert!(
                !matches!(i.location(), rune::MenuLocation::Named(m) if m == "Printer"),
                "{}",
                i.title()
            );
            assert!(!PRINTER_WORDS.contains(&i.title()), "{}", i.title());
        }
        assert!(items.iter().any(|i| i.item_id() == "file-export"));
        assert!(items.iter().any(|i| i.item_id() == "file-proof"));
        let native = crate::menus::items(&s, true);
        assert!(
            native
                .iter()
                .all(|i| !crate::menus::is_printer_item(i.item_id()))
        );
        // No two separators in a row are left behind.
        for m in ["File", "Edit", "View", "Help"] {
            let seps: Vec<bool> = items
                .iter()
                .filter(|i| matches!(i.location(), rune::MenuLocation::Named(n) if n == m))
                .map(|i| i.is_separator())
                .collect();
            assert!(!seps.windows(2).any(|w| w[0] && w[1]), "{m}");
            assert_ne!(seps.first(), Some(&true), "{m}");
        }

        // Shortcuts: ⌘P, ⇧⌘P, ⇧⌘J, ⇧⌘H do nothing; the sheet leaves them out.
        for a in [
            Action::Print,
            Action::AddToQueue,
            Action::ShowQueue,
            Action::ShowHistory,
        ] {
            assert!(!keys::allowed(&s, a), "{a:?}");
        }
        assert!(keys::allowed(&s, Action::Export));
        let sheet_rows = keys::shortcuts(false);
        assert!(sheet_rows.iter().all(|r| !r.2.contains("Print sheet")
            && !r.2.contains("queue")
            && !r.2.contains("history")));
        assert!(sheet_rows.iter().any(|r| r.2.starts_with("Export")));
        assert_eq!(keys::shortcuts(true).len(), keys::SHORTCUTS.len());

        // Every printer command refuses, and nothing is asked of the printer.
        s.request_print();
        s.request_nozzle_check();
        s.request_maint(print::MaintOp::Clean);
        s.request_maint(print::MaintOp::Cut);
        s.request_start(None);
        s.manual(print::ManualOp::HomeAndCap);
        s.begin_hold(print::HoldMove::CarriageAway);
        s.open_lpi_test();
        s.add_to_queue();
        assert!(matches!(s.print_flow, PrintFlow::Idle));
        assert!(s.hold.is_none() || s.print_flow.manual().is_none());
        assert!(!s.lpi.open);
        assert!(s.device.lock().unwrap().request.is_none());
        assert_eq!(s.jobs.jobs.len(), 1, "nothing joins the queue");
        assert_eq!(s.message.as_deref(), Some(OFF));
        assert!(s.manual_ready().is_err());
        // The queue never starts its waiting job.
        s.jobs.start();
        s.link = device::Link::Ready;
        assert!(!s.printer_free_for_queue());
        s.pump_queue();
        assert!(s.jobs.active.is_none());
        s.link = device::Link::Absent;
        s.jobs.pause();
        // The panel's keys are dropped.
        s.device.lock().unwrap().panel_request = Some(crate::panel::PanelAction::HomeAndCap);
        s.device.lock().unwrap().changed = true;
        s.device.lock().unwrap().link = device::Link::Ready;
        s.poll_print();
        assert!(s.device.lock().unwrap().panel_request.is_none());
        assert_eq!(
            s.link,
            device::Link::Absent,
            "the service's word is ignored"
        );
        assert!(matches!(s.print_flow, PrintFlow::Idle));

        // The right panel: Layout and Media only, no printable width.
        let ins = inspector_app(false);
        assert!(has(&ins, "sec-0") && has(&ins, "sec-5"));
        assert_no_printer(&ins, "inspector");
        assert_eq!(rt_printable(&ins), f32::MAX);

        // The window: toolbar, status bar, no queue panel.
        let mut rt = app(s);
        assert_no_printer(&rt, "workspace");
        assert!(has(&rt, "export"), "Export… in place of Print sheet");
        assert!(has(&rt, "preflight-chip"));
        click(&mut rt, "export");
        assert!(rt.state.export.open, "Export… opens File › Export…");
        rt.state.export.open = false;
        settle(&mut rt);

        // Every menu of the in-window bar.
        for m in ["File", "Edit", "View", "Help"] {
            rt.state
                .menubar
                .set_open_menu(Some(&format!("menubar-menu-{m}")));
            settle(&mut rt);
            assert_no_printer(&rt, m);
        }
        rt.state.menubar.set_open_menu(None);
        assert!(!has(&rt, "menubar-menu-Printer"));

        // The halftone panel (a tall window, as its own tests use): no
        // LPI test print.
        let mut ht = Runtime::new(
            halftone_sheet(false),
            crate::view::view,
            (1440.0, 1400.0),
            Env::new(true, 1.0),
        );
        settle(&mut ht);
        assert!(has(&ht, "ht-remove"), "the panel is up");
        assert_no_printer(&ht, "halftone panel");
        let mut ht_on = Runtime::new(
            halftone_sheet(true),
            crate::view::view,
            (1440.0, 1400.0),
            Env::new(true, 1.0),
        );
        settle(&mut ht_on);
        assert!(
            has(&ht_on, "ht-lpi-test"),
            "and with the tools on it is there"
        );

        // The shortcut sheet.
        rt.state.help = Some(crate::Help::Shortcuts);
        settle(&mut rt);
        assert_no_printer(&rt, "shortcuts");
        assert!(!words(&rt).iter().any(|w| w == "Print sheet"));
        rt.state.help = Some(crate::Help::GettingStarted);
        settle(&mut rt);
        assert_no_printer(&rt, "getting started");
        rt.state.help = None;

        // Settings: the sidebar without the printer's pages, a note, and
        // every page that is left.
        rt.state.open_prefs();
        settle(&mut rt);
        assert!(
            has(&rt, "prefs-printer-hidden"),
            "{:?}",
            keys_shown(&rt)
                .into_iter()
                .filter(|k| k.starts_with("prefs") || k.starts_with("help"))
                .collect::<Vec<_>>()
        );
        for p in Page::ALL {
            let key = format!("prefs-page-{}", crate::view_prefs::page_key(p));
            assert_eq!(has(&rt, &key), !p.is_printer(), "{p:?}");
        }
        for p in Page::ALL.into_iter().filter(|p| !p.is_printer()) {
            rt.state.prefs_open_page(p);
            settle(&mut rt);
            assert_no_printer(&rt, p.title());
        }
        // A link to a printer page lands on Printer tools.
        rt.state.prefs_open_page(Page::Maintenance);
        assert_eq!(rt.state.prefs.page, Page::PrinterTools);
        // A search finds no printer page.
        assert!(
            crate::prefs::pages_for("power flush", false).is_empty()
                && crate::prefs::pages_for("hot folder", false).is_empty()
        );
        settle(&mut rt);
        assert!(has(&rt, "prefs-tools-when-on"));
        assert!(has(&rt, "prefs-printer-tools"));
    }

    /// The same walk with the printer tools on finds the printer's controls
    /// (the walk above would notice them).
    #[test]
    fn with_the_printer_tools_on_the_printer_controls_are_there() {
        let rt = app(sheet(true));
        for k in ["printer-menu", "print", "print-more", "status-printer"] {
            assert!(has(&rt, k), "{k}");
        }
        assert!(!has(&rt, "export"));
        // The print-only settings the design-only walk looks for are there.
        let ins = inspector_app(true);
        for k in [
            "sec-1",
            "sec-2",
            "sec-3",
            "sec-4",
            "mirror",
            "auto-cut",
            "speed",
            "feather",
            "direction",
            "ink-total",
            "media-printable",
        ] {
            assert!(has(&ins, k), "{k}");
        }
        assert!(rt_printable(&ins) < 400.0);
        let mut ht = Runtime::new(
            halftone_sheet(true),
            crate::view::view,
            (1440.0, 1400.0),
            Env::new(true, 1.0),
        );
        settle(&mut ht);
        assert!(has(&ht, "ht-white-info"));
        let mut st = sheet(true);
        st.open_prefs();
        st.prefs_open_page(Page::Media);
        let mut pr = app(st);
        assert!(has(&pr, "prefs-page-print-defaults"));
        // The start margin lives with the carriage travel, in Calibration.
        pr.state.prefs_open_page(Page::Calibration);
        settle(&mut pr);
        assert!(has(&pr, "prefs-start-margin") && has(&pr, "prefs-travel-measure"));
        pr.state.prefs_open_page(Page::PrintDefaults);
        settle(&mut pr);
        assert!(words(&pr).iter().any(|w| w == "Print speed"));
        let items = crate::menus::items(&rt.state, false);
        assert!(items.iter().any(|i| i.item_id() == "file-print"));
        assert!(items.iter().any(|i| i.item_id() == "printer-start"));
    }

    #[test]
    fn the_settings_switch_and_the_welcome_dialog() {
        // Settings › General › Printer tools: the switch turns them off and on.
        let mut s = sheet(true);
        s.open_prefs();
        s.prefs_open_page(Page::PrinterTools);
        let mut rt = app(s);
        assert!(has(&rt, "prefs-page-connection"));
        assert!(!has(&rt, "prefs-printer-hidden"));
        click(&mut rt, "prefs-printer-tools");
        assert!(!rt.state.printer_tools());
        assert!(has(&rt, "prefs-printer-hidden"));
        assert!(!has(&rt, "prefs-page-connection"));
        assert!(has(&rt, "prefs-tools-when-on"));
        click(&mut rt, "prefs-printer-tools");
        assert!(rt.state.printer_tools());
        assert_eq!(rt.state.service_spawns, 1);
        // Turned off from a printer page: the page moves to Printer tools.
        rt.state.prefs_open_page(Page::InkWaste);
        rt.state.set_printer_tools(false);
        assert_eq!(rt.state.prefs.page, Page::PrinterTools);

        // Welcome: M1630 Pro preselected; No printer, Continue.
        let mut rt = app(State {
            welcome: Some(true),
            ..State::default()
        });
        for k in [
            "welcome-pro",
            "welcome-m1630",
            "welcome-no",
            "welcome-continue",
            "welcome-question",
        ] {
            assert!(has(&rt, k), "{k}");
        }
        let w = words(&rt);
        assert!(w.iter().any(|w| w == "Welcome to OpenDTF"));
        assert!(w.iter().any(|w| w == "Which printer do you use?"), "{w:?}");
        for tag in ["STABLE", "ALPHA", "DESIGN AND EXPORT"] {
            assert!(w.iter().any(|x| x == tag), "{tag}");
        }
        click(&mut rt, "welcome-no");
        assert_eq!(rt.state.welcome, Some(false));
        click(&mut rt, "welcome-continue");
        assert_eq!(rt.state.welcome, None);
        assert!(!rt.state.printer_tools());
        assert_eq!(rt.state.service_spawns, 0);
        assert!(has(&rt, "export"));
    }

    /// Off is refused while a job prints (and the service keeps running),
    /// and allowed once it has finished: the printer is then at rest (pump
    /// off, capped) and the service is asked to let go of it.
    #[test]
    fn turning_off_is_refused_mid_print_and_allowed_after_with_the_printer_at_rest() {
        use opendtf_usb::sim_wire::{SimHandle, sim_printer};
        let mut s = sheet(true);
        let dir = crate::project::tests::temp_dir("printer-tools-off");
        s.jobs.dir = Some(dir.clone());
        s.start_printer_service();
        assert_eq!(s.service_spawns, 1);
        // What the service says once it has found the printer started.
        s.link = device::Link::Ready;
        s.device.lock().unwrap().link = device::Link::Ready;
        let sims: Arc<Mutex<Vec<SimHandle>>> = Default::default();
        {
            let sims = sims.clone();
            s.sim_printer = Some(Box::new(move || {
                let (p, sim) = sim_printer(13_000);
                sims.lock().unwrap().push(sim);
                p
            }));
        }
        // Held at its start so it can't finish before the refusal is tried.
        s.sim_pause_at_start = true;
        s.add_to_queue();
        s.queue_toggle();
        let t = Instant::now();
        while s.print_flow.printing().is_none() {
            s.poll_print();
            s.pump_queue();
            assert!(t.elapsed() < Duration::from_secs(60), "never started");
            std::thread::sleep(Duration::from_millis(2));
        }
        // Mid-print: refused, nothing changes.
        assert!(!s.set_printer_tools(false));
        assert!(s.printer_tools());
        assert!(s.message.as_deref().unwrap_or("").contains("printing"));
        {
            let d = s.device.lock().unwrap();
            assert!(d.alive && !d.stop, "the service keeps running");
        }
        // Also through the View menu's path and while it runs on.
        s.toggle_pause();
        assert!(!s.set_printer_tools(false));
        let t = Instant::now();
        while s.jobs.active.is_some() || !matches!(s.print_flow, PrintFlow::Idle) {
            s.poll_print();
            s.pump_queue();
            if s.jobs.active.is_some() {
                assert!(s.printer_off_blocker().is_some());
            }
            assert!(t.elapsed() < Duration::from_secs(120), "never finished");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(s.jobs.history.len(), 1);
        assert!(s.jobs.history[0].outcome.ok(), "{:?}", s.jobs.history[0]);
        // Finished: allowed, through the clean stop.
        assert_eq!(s.printer_off_blocker(), None);
        assert!(s.set_printer_tools(false));
        assert!(!s.printer_tools());
        {
            let d = s.device.lock().unwrap();
            assert!(d.stop, "the service is asked to let go and end");
            assert_eq!(d.link, device::Link::Absent);
        }
        assert_eq!(s.link, device::Link::Absent);
        assert!(!s.jobs.armed, "the queue waits to be started again");
        let sims = sims.lock().unwrap();
        assert_eq!(sims.len(), 1);
        let sim = sims[0].lock().unwrap();
        assert!(sim.violations.is_empty(), "{:?}", sim.violations);
        assert!(sim.safe_at_rest().is_ok(), "{:?}", sim.safe_at_rest());
        drop(sim);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn off_is_refused_while_busy_starting_or_switching_drivers() {
        let mut s = sheet(true);
        s.link = device::Link::Starting { percent: 40 };
        assert!(!s.set_printer_tools(false));
        assert!(s.message.as_deref().unwrap().contains("starting up"));
        s.link = device::Link::Ready;
        s.device.lock().unwrap().hands_off = true;
        assert!(!s.set_printer_tools(false));
        assert!(s.message.as_deref().unwrap().contains("driver"));
        s.device.lock().unwrap().hands_off = false;
        s.print_flow = PrintFlow::MaintConfirm(print::MaintOp::Clean);
        assert!(!s.set_printer_tools(false));
        s.print_flow = PrintFlow::Idle;
        assert!(s.set_printer_tools(true) || s.printer_tools());
        assert!(s.set_printer_tools(false));
    }
}
