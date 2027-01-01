//! Preferences (⌘, on macOS; Edit → Settings… elsewhere): defaults for new
//! sheets, the theme, behavior and printer options. Saved as
//! `preferences.json` next to the other settings (the start-up script's
//! folder, see [`crate::project::settings_dir`]). Prices stay in their own
//! `prices.json` (`cost.rs`); the Preferences window edits them too.

use std::path::{Path, PathBuf};
use std::time::Duration;

use rune_kit::NumberFieldState;
use serde::{Deserialize, Serialize};

use crate::State;
use crate::media::Media;
use crate::theme::Theme;

pub const FILE: &str = "preferences.json";
/// The preferences file's format (written as `version`; a higher one is
/// from a newer OpenDTF).
pub const VERSION: u32 = 1;

/// Autosave choices, seconds (0 = off).
pub const AUTOSAVE_CHOICES: [(u32, &str); 5] = [
    (60, "Every minute"),
    (120, "Every 2 minutes"),
    (300, "Every 5 minutes"),
    (600, "Every 10 minutes"),
    (0, "Off"),
];

/// A Settings page (the window's sidebar), grouped by what you're doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Page {
    #[default]
    General,
    Appearance,
    PrinterTools,
    Updates,
    Media,
    ShirtSizes,
    PrintDefaults,
    HotFolder,
    Connection,
    Printers,
    Calibration,
    Maintenance,
    Schedule,
    InkWaste,
    Panel,
    Costs,
    Pricing,
}

impl Page {
    /// Sidebar order: the ten pages. The other variants are the pages that
    /// were merged into these (see [`Page::canonical`]); links to them still
    /// work and land on the page that holds them now.
    pub const ALL: [Page; 10] = [
        Page::General,
        Page::Updates,
        Page::Media,
        Page::PrintDefaults,
        Page::HotFolder,
        Page::Printers,
        Page::Connection,
        Page::Calibration,
        Page::Maintenance,
        Page::Costs,
    ];
    /// Every page that ever had its own sidebar entry (the merged ones too).
    pub const EVERY: [Page; 17] = [
        Page::General,
        Page::Appearance,
        Page::PrinterTools,
        Page::Updates,
        Page::Media,
        Page::ShirtSizes,
        Page::PrintDefaults,
        Page::HotFolder,
        Page::Connection,
        Page::Printers,
        Page::Calibration,
        Page::Maintenance,
        Page::Schedule,
        Page::InkWaste,
        Page::Panel,
        Page::Costs,
        Page::Pricing,
    ];
    /// Sidebar groups, in order.
    pub const GROUPS: [&'static str; 4] = ["App", "Sheets & jobs", "Printers", "Business"];

    /// The page that holds this one now (itself for the ten).
    pub fn canonical(self) -> Page {
        match self {
            Page::Appearance | Page::PrinterTools => Page::General,
            Page::ShirtSizes => Page::Media,
            Page::Schedule | Page::InkWaste => Page::Maintenance,
            Page::Panel => Page::Connection,
            Page::Pricing => Page::Costs,
            p => p,
        }
    }

    /// The old pages merged into this one, in the order they follow it.
    pub fn merged(self) -> &'static [Page] {
        match self {
            Page::General => &[Page::Appearance, Page::PrinterTools],
            Page::Media => &[Page::ShirtSizes],
            Page::Maintenance => &[Page::Schedule, Page::InkWaste],
            Page::Connection => &[Page::Panel],
            Page::Costs => &[Page::Pricing],
            _ => &[],
        }
    }

    pub fn group(self) -> &'static str {
        match self.canonical() {
            Page::General | Page::Updates => "App",
            Page::Media | Page::PrintDefaults | Page::HotFolder => "Sheets & jobs",
            Page::Costs => "Business",
            _ => "Printers",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Page::General => "General",
            Page::Appearance => "Appearance",
            Page::PrinterTools => "Printer tools",
            Page::Updates => "Updates",
            Page::Media => "Media & layout",
            Page::ShirtSizes => "Shirt sizes",
            Page::PrintDefaults => "Print defaults",
            Page::HotFolder => "Hot folder",
            Page::Connection => "M1630",
            Page::Printers => "Printers",
            Page::Calibration => "Calibration",
            Page::Maintenance => "Maintenance",
            Page::Schedule => "Schedule",
            Page::InkWaste => "Ink & waste",
            Page::Panel => "Panel & cutter",
            Page::Costs => "Costs & pricing",
            Page::Pricing => "Pricing",
        }
    }

    /// The line under the page title.
    pub fn description(self) -> &'static str {
        match self {
            Page::General => "How OpenDTF looks and works.",
            Page::Appearance => "Light or dark, or follow the system.",
            Page::PrinterTools => "Show the tools for printing on a Lancelot M1630 or M1630 Pro.",
            Page::Updates => "Keep OpenDTF up to date.",
            Page::Media => "The film and spacing new sheets start with, and shirt sizes.",
            Page::ShirtSizes => {
                "The largest print area for each shirt size, used by Shirt size in the control \
                 bar. Common sizes are built in; change them to match your blanks."
            }
            Page::PrintDefaults => "How new sheets print, until you change them in Output.",
            Page::HotFolder => "Artwork saved into a folder joins the queue as a new sheet.",
            Page::Connection => "Connection, profile, start-up and front panel.",
            Page::Printers => "Every printer you can pick in the Print dialog.",
            Page::Calibration => {
                "Match OpenDTF to this printer and your film. Each test prints one strip; pick \
                 the best block."
            }
            Page::Maintenance => {
                "Keeping the head and white ink healthy: cleaning, schedules, the waste bottle."
            }
            Page::Schedule => "Care that runs on its own, and what keeps it running.",
            Page::InkWaste => {
                "Keep white ink moving, and know when the waste bottle needs emptying."
            }
            Page::Panel => "The printer's front panel and its Film Cutting Switch.",
            Page::Costs => "What a print costs you, and what you charge.",
            Page::Pricing => "Your prices: what you charge for transfers and finished shirts.",
        }
    }

    /// What the search matches besides the title: the page's setting names
    /// and the words people look for.
    pub fn keywords(self) -> &'static [&'static str] {
        match self {
            Page::General => &[
                "open the last project",
                "launch",
                "rulers",
                "units",
                "inches",
                "millimeters",
                "autosave",
                "crash recovery",
                "save",
                "grid",
                "snap",
                "subdivisions",
            ],
            Page::Appearance => &["theme", "dark", "light", "system", "colors"],
            Page::PrinterTools => &[
                "printer tools",
                "i print on a lancelot m1630 or m1630 pro",
                "m1630",
                "design only",
                "export only",
                "no printer",
                "printer menu",
                "usb",
                "driver",
                "show printer tools",
            ],
            Page::Updates => &[
                "check for updates",
                "install updates automatically",
                "automatic updates",
                "version",
                "github",
                "new release",
                "what's new",
            ],
            Page::Media => &[
                "roll",
                "sheet",
                "width",
                "size",
                "gap",
                "spacing",
                "apply to this sheet",
                "film",
            ],
            Page::ShirtSizes => &[
                "shirt size",
                "shirt sizes",
                "adult",
                "youth",
                "toddler",
                "hoodie",
                "tote",
                "print area",
                "max width",
                "max height",
                "one copy per size",
                "blanks",
            ],
            Page::PrintDefaults => &["print speed", "high", "medium", "low", "quality"],
            Page::HotFolder => &[
                "hot folder",
                "watch folder",
                "automatic import",
                "queue",
                "done",
                "failed",
                "nest",
                "workflow",
            ],
            Page::Connection => &[
                "printer",
                "printer model",
                "printer profile",
                "profile",
                "toml",
                "alpha",
                "beta",
                "stable",
                "model",
                "m1630",
                "original",
                "pro",
                "status",
                "start-up",
                "startup script",
                "fast head start-up",
                "start-up log",
                "usb",
                "driver",
                "winusb",
                "lancelot",
                "colorbox",
                "usb ports",
                "port",
                "settings folder",
            ],
            Page::Printers => &[
                "printer",
                "printers",
                "add a printer",
                "system printer",
                "printers on this computer",
                "proof",
                "epson",
                "ecotank",
                "canon",
                "sublimation",
                "paper",
                "margins",
                "mirror",
                "icc",
                "color profile",
                "resolution",
                "split pages",
                "tiling",
            ],
            Page::Calibration => &[
                "two-way alignment",
                "bidirectional",
                "doubled lines",
                "carriage travel",
                "printable width",
                "travel-test",
                "calibrate",
                "measure",
                "start margin",
                "print start",
                "x margin",
            ],
            Page::Maintenance => &[
                "head cleaning",
                "clean during long prints",
                "passes since last clean",
                "nozzle check",
                "power flush",
                "purge",
                "load ink",
                "clog",
                "run now",
            ],
            Page::Schedule => &[
                "scheduled maintenance",
                "schedule",
                "overnight",
                "maintenance history",
                "full maintenance",
                "first connect",
                "daily",
                "awake",
                "sleep",
                "battery",
            ],
            Page::InkWaste => &[
                "waste ink bottle",
                "waste",
                "emptied",
                "white ink",
                "after start-up",
                "stirring",
                "stir",
                "circulation",
                "circulate",
                "agitation",
                "mixing",
                "settling",
                "pigment",
                "run time",
                "interval",
                "lancelot default",
                "holiday mode",
            ],
            Page::Panel => &[
                "panel",
                "keep the printer's panel on the ready screen",
                "keys",
                "manual cutter",
                "film cutting switch",
                "cut",
            ],
            Page::Costs => &["prices", "ink", "film", "cost", "currency", "estimate"],
            Page::Pricing => &[
                "your prices",
                "selling price",
                "price per square inch",
                "markup",
                "per inch of film",
                "minimum",
                "round up",
                "quantity discounts",
                "blank shirt",
                "pressing",
                "quote",
                "customer proof",
                "profit",
            ],
        }
    }

    /// The page matches a search (case-insensitive; an empty query matches).
    /// A search hit: the page's title, group or keywords, or those of a
    /// page merged into it (its old name too: "Connection", "Schedule").
    pub fn matches(self, query: &str) -> bool {
        let q = query.trim().to_lowercase();
        let own = |p: Page| {
            p.title().to_lowercase().contains(&q)
                || p.old_title().to_lowercase().contains(&q)
                || p.keywords().iter().any(|k| k.contains(&q))
        };
        q.is_empty()
            || self.group().to_lowercase().contains(&q)
            || own(self)
            || self.merged().iter().any(|p| own(*p))
    }

    /// The name the page had in the sidebar before 1.11 (the same for most).
    pub fn old_title(self) -> &'static str {
        match self {
            Page::Connection => "Connection",
            Page::Costs => "Costs",
            p => p.title(),
        }
    }

    /// The page an old tab index (Defaults, Appearance, Behavior, Printer,
    /// Costs) now lives on.
    pub fn from_old_tab(tab: usize) -> Page {
        match tab {
            0 => Page::Media,
            1 => Page::Appearance,
            2 => Page::General,
            3 => Page::Connection,
            _ => Page::Costs,
        }
    }

    /// The next (or previous) page in sidebar order among `pages`.
    pub fn step(self, pages: &[Page], d: i32) -> Page {
        let Some(i) = pages.iter().position(|p| *p == self) else {
            return pages.first().copied().unwrap_or(self);
        };
        let n = pages.len() as i32;
        pages[(i as i32 + d).clamp(0, n - 1) as usize]
    }
}

impl Page {
    /// A page that is only about printing on the M1630 Pro, hidden while
    /// the printer tools are off: the Printer section, Print defaults (the
    /// print speed) and the Hot folder (it fills the print queue).
    /// Printers stays: a design-only shop may still print on a printer on
    /// this computer.
    pub fn is_printer(self) -> bool {
        (self.group() == "Printers" && self != Page::Printers)
            || matches!(self, Page::PrintDefaults | Page::HotFolder)
    }
}

/// The pages a search shows, in sidebar order. With the printer tools off
/// (`printer_tools` false) the printer's pages are left out.
pub fn pages_for(query: &str, printer_tools: bool) -> Vec<Page> {
    Page::ALL
        .into_iter()
        .filter(|p| printer_tools || !p.is_printer())
        .filter(|p| p.matches(query))
        .collect()
}

/// The installer's answer to "Which printer do you use from this PC?"
/// (Windows: `{userappdata}\OpenDTF\first-run.json`, e.g. `{"printer_tools":
/// true, "printer_model": "m1630"}`), read once on the first launch and then
/// removed. `printer_model` is optional (the setup .exe and installers before
/// 1.8.5 write only `printer_tools`; OpenDTF then asks which printer it is
/// when one connects).
pub const FIRST_RUN_FILE: &str = "first-run.json";

/// The installer's answer.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct FirstRun {
    pub printer_tools: bool,
    #[serde(default)]
    pub printer_model: Option<String>,
}

impl FirstRun {
    /// The model it names, if it's one OpenDTF knows (an unknown key is
    /// ignored: OpenDTF asks).
    pub fn model(&self) -> Option<opendtf_protocol::model::PrinterModel> {
        self.printer_model
            .as_deref()
            .and_then(opendtf_protocol::model::PrinterModel::from_key)
    }
}

/// Read and remove the installer's first-run file, or `None` if there is
/// none or it doesn't read (then it is removed too, and the app asks).
pub fn take_first_run(dir: &Path) -> Option<FirstRun> {
    let path = dir.join(FIRST_RUN_FILE);
    let text = std::fs::read(&path).ok()?;
    let _ = std::fs::remove_file(&path);
    // A UTF-8 byte order mark (some Windows tools write one) is fine.
    let text = text.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&text);
    serde_json::from_slice::<FirstRun>(text).ok()
}

/// Files only an OpenDTF that has been used leaves in the settings folder:
/// any of them means this isn't a new install.
const USED_MARKERS: [&str; 7] = [
    FILE,
    "preferences.json.bak",
    "recent-projects.txt",
    "prices.json",
    "print-presets.json",
    "startup.log",
    "startup-script.bin",
];

/// OpenDTF has been used with this settings folder before (preferences, a
/// recent project, prices, presets, a start-up log or the queue).
pub fn existing_install(dir: &Path) -> bool {
    USED_MARKERS.iter().any(|f| dir.join(f).exists()) || dir.join(crate::queue::DIR).is_dir()
}

/// How the first launch decides the printer tools.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FirstLaunch {
    /// Used before: printer tools as saved (on for anyone from before 1.3).
    Existing,
    /// A new install the Windows installer answered for.
    Installer(bool),
    /// A new install: ask ("Welcome to OpenDTF").
    Ask,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    /// Media of a new sheet (roll or sheet, width).
    pub media: Media,
    /// Print start margin of a new sheet, mm.
    pub margin_mm: f32,
    /// Print speed of a new sheet.
    #[serde(with = "crate::project::print_speed")]
    pub print_speed: opendtf_protocol::pass::PrintSpeed,
    /// Which printer this is (Settings › M1630, or the question when a
    /// printer first connects). `None` on a new install until chosen;
    /// preferences from before 1.8.4 load as the M1630 Pro.
    #[serde(
        default = "crate::project::printer_model::pro",
        with = "crate::project::printer_model"
    )]
    pub printer_model: Option<opendtf_protocol::model::PrinterModel>,
    /// The loaded printer profile (`file:<id>`) the user confirmed trying on
    /// the printer; until then nothing moves with it.
    pub profile_confirmed: Option<String>,
    /// White inflation of a new sheet, 720 dpi px (negative: choke). Set
    /// by the white choke test or Settings › Calibration › White edges.
    pub inflate_px: i32,
    /// Display units: inches (true) or millimeters.
    pub inch: bool,
    /// Gap between items (auto-nest, new items), mm.
    pub gap_mm: f32,
    pub theme: Theme,
    /// Crash-recovery autosave interval, seconds; 0 = off.
    pub autosave_secs: u32,
    /// Rulers at launch.
    pub rulers: bool,
    /// Reopen the most recent project at launch.
    pub open_last: bool,
    /// Keep the printer's panel on the ready screen while idle (the panel
    /// keep-alive; off leaves the printer's own screen alone).
    pub keep_alive: bool,
    /// Run a manual cut (no film feed) when the printer's Film Cutting
    /// Switch is pressed. Off by default: the switch is then ignored.
    pub manual_cutter: bool,
    /// Pack each head waveform byte's write, address and read-back into
    /// one transfer during the built-in start-up. On by default since 1.0;
    /// turned off again automatically if a fast start-up fails.
    pub fast_startup: bool,
    /// The 1.0 default (fast start-up on) has been applied once to these
    /// preferences, so a later "off" (by hand or after a failure) sticks.
    #[serde(default)]
    pub fast_default_applied: bool,
    /// The color picker's recent colors, newest first.
    pub recent_colors: Vec<[u8; 3]>,
    /// The color picker's saved swatches.
    pub swatches: Vec<[u8; 3]>,
    /// The Halftone & knockout panel's recent shirt colors, newest first.
    pub recent_shirts: Vec<[u8; 3]>,
    /// The finest screen frequency (lpi) the LPI test sheet held on this
    /// film and press, as the user noted it; finer screens get a warning.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lpi_held: Option<f32>,
    /// Clean the head during long prints after this many printed passes,
    /// counted across jobs, at a safe point between passes (0 = off). One of
    /// [`crate::print::CLEAN_EVERY_CHOICES`]; Colorbox's driver uses 800.
    pub clean_every_passes: u32,
    /// Passes printed since the last completed head clean (any clean: during
    /// a print, Head cleaning, Power flush). Saved across sessions.
    pub passes_since_clean: u32,
    /// Two-way alignment per print speed (High, Medium, Low), in encoder
    /// counts (1/720 in), added to the home-ward fire start; clamped to
    /// ±[`opendtf_protocol::pass::HOME_ADJUST_MAX`] when a job uses it.
    pub bidi_adjust: [i32; 3],
    /// Ask GitHub at each launch and once a day while open whether a newer
    /// OpenDTF is out.
    pub check_updates: bool,
    /// When the automatic check last got an answer, seconds since 1970.
    pub update_checked_at: u64,
    /// The newer release that check found (shown at launch without asking).
    pub update_latest: Option<crate::update::Release>,
    /// A release the user chose to skip (its tag): no automatic notice for it.
    pub update_skip: String,
    /// Settings › Updates › Install updates automatically: download newer
    /// releases in the background (signature verified) and install them on
    /// quit or restart. On by default, also for preferences from before 1.4
    /// (they have no such key). Nothing happens while `check_updates` is off.
    pub auto_install: bool,
    /// An update being installed as OpenDTF quit (What's new next launch).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub update_installing: Option<crate::updater::Installing>,
    /// Snapping, smart guides and the grid (View menu).
    pub snap: crate::snap::SnapPrefs,
    /// Settings → Hot folder (off by default).
    pub hot_folder: crate::hotfolder::HotFolder,
    /// Settings → Printer → White ink: how long and how often the printer
    /// stirs and circulates its white ink (Lancelot defaults).
    pub white_ink: WhiteInk,
    /// File › Export…: the last-used settings.
    pub export: crate::export::ExportPrefs,
    /// Settings › Costs & pricing: the shop's selling prices.
    pub pricing: crate::pricing::Pricing,
    /// File › Customer proof…: the last-used settings.
    pub proof: crate::proof::ProofPrefs,
    /// Settings › General › Printer tools ("I print on a Lancelot M1630 or M1630 Pro"). Off =
    /// design and export only: no printer menus or status, and the printer
    /// service (USB) never runs. On for everyone from before 1.3.
    pub printer_tools: bool,
    /// The 1.3 default (printer tools on) has been applied once to these
    /// preferences (an older file has no `printer_tools`).
    #[serde(default)]
    pub printer_tools_applied: bool,
    /// Windows: OpenDTF's printer driver is in Windows' driver store (the
    /// last switch installed it), so while the printer is unplugged Settings
    /// › Printer tools doesn't offer the install again. Cleared when the
    /// printer shows up on another driver ([`crate::driver`]).
    #[serde(default)]
    pub driver_staged: bool,
    /// The 1.5 default (View › Show Grid on) has been applied once to these
    /// preferences, so a later "off" sticks.
    #[serde(default)]
    pub grid_default_applied: bool,
    /// The 1.12.4 far-side film guard notice was answered (or never needed:
    /// new installs start with it done; preferences from before it read
    /// false, so an upgrader is asked once).
    #[serde(default)]
    pub far_guard_notice_done: bool,
    /// The one-design "add more designs" hint was closed, or a sheet has
    /// had two or more designs: it never shows again on this computer.
    #[serde(default)]
    pub add_more_hint_done: bool,
    /// Settings › Media & layout › Shirt sizes: each size's largest print area (Shirt size
    /// in the options bar). Older preferences get the built-in sizes.
    pub shirt_sizes: crate::shirt::ShirtSizes,
    /// One copy per size…: auto-nest the sheet after adding (on by default).
    pub size_order_nest: bool,
    /// Settings › Maintenance › Scheduled maintenance (off by default).
    pub maint_schedule_on: bool,
    /// The schedules (a twice-a-day one is ready to switch on).
    pub maint_schedules: Vec<crate::schedule::Schedule>,
    /// Scheduled runs and Printer-menu maintenance, newest first (90 days).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub maint_history: Vec<crate::schedule::HistoryEntry>,
    /// When a sheet print last ended, seconds since 1970 (scheduled
    /// maintenance skips a run right after a print).
    pub last_print_end: i64,
    /// When the printer last printed or ran maintenance, seconds since 1970
    /// (for "after N hours idle").
    pub last_printer_activity: i64,
    /// Settings › Maintenance: stir and circulate about a minute after every
    /// start-up (on by default).
    pub white_kick: bool,
    /// Windows, advanced: Settings › M1630 › USB driver › Ports… (off by default).
    pub usb_ports: crate::usb_ports::UsbPorts,
    /// Settings › Maintenance: offer Full maintenance on the day's first
    /// connect (on by default; `daily.rs`).
    pub daily_offer: bool,
    /// When it was last offered, seconds since 1970 (once a day).
    pub daily_offered: i64,
    /// Settings › Maintenance: keep the computer awake from 30 minutes
    /// before a scheduled run until it's done (on by default).
    pub keep_awake: bool,
    /// Where the window was when OpenDTF last closed (reopened there:
    /// `window_fit::restore_plan`). `None`: open centered.
    pub window: Option<crate::window_fit::SavedWindow>,
    /// Settings › Maintenance › Waste ink bottle (`waste.rs`).
    pub waste: crate::waste::Waste,
    /// Settings › M1630: printers on the computer's own driver, added
    /// to print sheets on (`sysprint.rs`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sys_printers: Vec<crate::sysprint::SysPrinter>,
    /// Settings › Printers: printers on OpenDTF's own driver (`escp_ui.rs`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub escp_printers: Vec<crate::escp_ui::EscpPrinter>,
}

/// The white-ink timing the user set: run times in seconds, intervals in
/// minutes (start to start), as the printer takes them
/// ([`opendtf_usb::maint::WhiteTiming`]). Missing keys are the Lancelot
/// (vendor) defaults: stir 60 s every 30 min, circulate 60 s every 1438 min.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WhiteInk {
    pub stir_for_s: u16,
    pub stir_every_min: u16,
    pub circulate_for_s: u16,
    pub circulate_every_min: u16,
}

impl Default for WhiteInk {
    fn default() -> Self {
        Self::from_timing(WhiteTiming::default())
    }
}

impl WhiteInk {
    pub fn from_timing(t: WhiteTiming) -> Self {
        Self {
            stir_for_s: t.stir_for_s,
            stir_every_min: t.stir_every_min,
            circulate_for_s: t.loop_for_s,
            circulate_every_min: t.loop_every_min,
        }
    }

    /// The timing to send: this one, or the Lancelot defaults if it is out of
    /// range (a hand-edited file); never anything outside the tested ranges.
    pub fn timing(&self) -> WhiteTiming {
        WhiteTiming {
            loop_every_min: self.circulate_every_min,
            loop_for_s: self.circulate_for_s,
            stir_every_min: self.stir_every_min,
            stir_for_s: self.stir_for_s,
        }
        .or_default()
    }

    /// The stirring differs from the Lancelot default.
    pub fn stir_changed(&self) -> bool {
        let d = Self::default();
        (self.stir_for_s, self.stir_every_min) != (d.stir_for_s, d.stir_every_min)
    }

    /// The circulation differs from the Lancelot default.
    pub fn circulate_changed(&self) -> bool {
        let d = Self::default();
        (self.circulate_for_s, self.circulate_every_min)
            != (d.circulate_for_s, d.circulate_every_min)
    }
}

use opendtf_usb::maint::{WHITE_INTERVAL_MIN_RANGE, WHITE_WORK_S_RANGE, WhiteTiming};

/// White-ink fields (`PrefsUi::white_fields`): stir run, stir interval,
/// circulation run, circulation interval.
pub const W_STIR_FOR: usize = 0;
pub const W_STIR_EVERY: usize = 1;
pub const W_LOOP_FOR: usize = 2;
pub const W_LOOP_EVERY: usize = 3;

/// Is a run time (`for_s`) or interval field?
pub fn white_field_is_run(i: usize) -> bool {
    i == W_STIR_FOR || i == W_LOOP_FOR
}

/// Is `v` allowed in white-ink field `i`?
pub fn white_value_ok(i: usize, v: f64) -> bool {
    let r = if white_field_is_run(i) {
        WHITE_WORK_S_RANGE
    } else {
        WHITE_INTERVAL_MIN_RANGE
    };
    v.fract() == 0.0 && v >= *r.start() as f64 && v <= *r.end() as f64
}

/// "30 min", "1 h", "23 h 58 min".
pub fn fmt_minutes(m: u16) -> String {
    match (m / 60, m % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

/// Field `i`'s value in `w`.
pub fn white_get(w: &WhiteInk, i: usize) -> u16 {
    match i {
        W_STIR_FOR => w.stir_for_s,
        W_STIR_EVERY => w.stir_every_min,
        W_LOOP_FOR => w.circulate_for_s,
        _ => w.circulate_every_min,
    }
}

fn white_set(w: &mut WhiteInk, i: usize, v: u16) {
    match i {
        W_STIR_FOR => w.stir_for_s = v,
        W_STIR_EVERY => w.stir_every_min = v,
        W_LOOP_FOR => w.circulate_for_s = v,
        _ => w.circulate_every_min = v,
    }
}

impl Prefs {
    /// The two-way alignment for `speed`, clamped.
    pub fn bidi_adjust_for(&self, speed: opendtf_protocol::pass::PrintSpeed) -> i32 {
        opendtf_protocol::pass::clamp_home_adjust(self.bidi_adjust[speed as usize])
    }
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            media: Media::default(),
            margin_mm: crate::Print::default().margin_mm,
            print_speed: opendtf_protocol::pass::PrintSpeed::High,
            printer_model: Some(opendtf_protocol::model::PrinterModel::Pro),
            profile_confirmed: None,
            inflate_px: 0,
            inch: true,
            gap_mm: 5.0,
            theme: Theme::Dark,
            autosave_secs: crate::project::AUTOSAVE_EVERY.as_secs() as u32,
            rulers: true,
            open_last: false,
            keep_alive: true,
            manual_cutter: false,
            fast_startup: true,
            fast_default_applied: true,
            clean_every_passes: crate::print::DEFAULT_CLEAN_EVERY_PASSES,
            passes_since_clean: 0,
            bidi_adjust: [0; 3],
            recent_colors: Vec::new(),
            swatches: Vec::new(),
            recent_shirts: Vec::new(),
            lpi_held: None,
            check_updates: true,
            update_checked_at: 0,
            update_latest: None,
            update_skip: String::new(),
            auto_install: true,
            update_installing: None,
            snap: crate::snap::SnapPrefs::default(),
            hot_folder: crate::hotfolder::HotFolder::default(),
            white_ink: WhiteInk::default(),
            export: crate::export::ExportPrefs::default(),
            pricing: crate::pricing::Pricing::default(),
            proof: crate::proof::ProofPrefs::default(),
            printer_tools: true,
            printer_tools_applied: true,
            driver_staged: false,
            grid_default_applied: true,
            far_guard_notice_done: true,
            add_more_hint_done: false,
            shirt_sizes: crate::shirt::ShirtSizes::default(),
            size_order_nest: true,
            maint_schedule_on: false,
            maint_schedules: vec![crate::schedule::Schedule::default()],
            maint_history: Vec::new(),
            last_print_end: 0,
            last_printer_activity: 0,
            usb_ports: crate::usb_ports::UsbPorts::default(),
            white_kick: true,
            daily_offer: true,
            daily_offered: 0,
            keep_awake: true,
            window: None,
            waste: crate::waste::Waste::default(),
            sys_printers: Vec::new(),
            escp_printers: Vec::new(),
        }
    }
}

impl Prefs {
    pub fn path(dir: &Path) -> PathBuf {
        dir.join(FILE)
    }

    /// The saved preferences, or the defaults (missing file). A damaged or
    /// newer file keeps every setting that reads (see [`crate::store`]) and
    /// leaves a warning for the app.
    pub fn load(dir: &Path) -> Self {
        let l = Self::load_checked(dir);
        if let Some(w) = l.warning {
            crate::store::warn(w);
        }
        l.value
    }

    /// [`Prefs::load`] and its warning.
    pub fn load_checked(dir: &Path) -> crate::store::Loaded<Self> {
        crate::printer_model::load_saved_profiles(dir);
        let mut l: crate::store::Loaded<Self> =
            crate::store::load_json(&Self::path(dir), VERSION, "Preferences");
        l.value.apply_one_time_defaults();
        l
    }

    /// Defaults that changed for existing preferences, applied once; true
    /// if one was (the preferences should be saved).
    /// 1.0: fast head start-up on (it was off and experimental before).
    /// 1.3: printer tools on (everyone before 1.3 had them), never asked.
    /// 1.5: the sheet grid shown (View › Show Grid; snapping to it stays as
    /// it was).
    pub fn apply_one_time_defaults(&mut self) -> bool {
        let mut changed = false;
        if !self.fast_default_applied {
            self.fast_startup = true;
            self.fast_default_applied = true;
            changed = true;
        }
        if !self.printer_tools_applied {
            self.printer_tools = true;
            self.printer_tools_applied = true;
            changed = true;
        }
        if !self.grid_default_applied {
            self.snap.show_grid = true;
            self.grid_default_applied = true;
            changed = true;
        }
        changed
    }

    /// Launch: the preferences, and whether the printer tools still need to
    /// be asked about. A settings folder OpenDTF has used is an existing
    /// install (printer tools as saved, the one-time defaults applied and
    /// saved); a new one takes the installer's answer if it left one, else
    /// asks. The installer's file is removed either way.
    pub fn launch(dir: &Path) -> (Self, FirstLaunch) {
        crate::printer_model::load_saved_profiles(dir);
        let existing = existing_install(dir);
        let installer = take_first_run(dir);
        if existing {
            let mut l = crate::store::load_json::<Self>(&Self::path(dir), VERSION, "Preferences");
            if let Some(w) = l.warning {
                crate::store::warn(w);
            }
            if l.value.apply_one_time_defaults() && Self::path(dir).exists() {
                let _ = l.value.save(dir);
            }
            return (l.value, FirstLaunch::Existing);
        }
        // A new install: which printer is asked when one first connects.
        let mut p = Self {
            printer_model: None,
            ..Self::default()
        };
        match installer {
            Some(f) => {
                let on = f.printer_tools;
                p.printer_tools = on;
                // The installer's printer, if it named one (with the M1630's
                // own print start, as choosing it in the app does).
                if let Some(m) = f.model().filter(|_| on) {
                    p.printer_model = Some(m);
                    p.margin_mm = m.default_margin_mm();
                    if !m.has_cutter() {
                        p.manual_cutter = false;
                    }
                }
                let _ = p.save(dir);
                (p, FirstLaunch::Installer(on))
            }
            None => (p, FirstLaunch::Ask),
        }
    }

    /// From the settings folder, outside a headless run.
    pub fn load_default() -> Self {
        let headless = std::env::args().any(|a| a.starts_with("--snap"));
        match crate::project::settings_dir() {
            Some(dir) if !headless => Self::load(&dir),
            _ => Self::default(),
        }
    }

    pub fn save(&self, dir: &Path) -> Result<(), String> {
        let mut v = serde_json::to_value(self).map_err(|e| e.to_string())?;
        if let Some(m) = v.as_object_mut() {
            m.insert("version".into(), VERSION.into());
        }
        let t = serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?;
        crate::project::write_atomic(&Self::path(dir), t.as_bytes())
    }

    /// `None` = autosave off.
    pub fn autosave(&self) -> Option<Duration> {
        (self.autosave_secs > 0).then(|| Duration::from_secs(self.autosave_secs as u64))
    }
}

/// The Preferences window's state.
#[derive(Debug)]
pub struct PrefsUi {
    pub prefs: Prefs,
    pub open: bool,
    /// The page shown.
    pub page: Page,
    /// The sidebar search.
    pub query: rune::TextEdit,
    /// Fields: custom roll width, custom sheet W, custom sheet H, margin, gap
    /// (lengths in display units; the margin in mm, as the Output section).
    pub fields: [NumberFieldState; 7],
    /// An open select ("prefs-media", "prefs-autosave").
    pub select: Option<&'static str>,
    /// Settings › Printers: the printer whose Edit… dialog is open.
    pub sys_edit: Option<usize>,
    /// Settings › M1630: the USB ports dialog (Windows).
    pub ports_open: bool,
    /// Settings › M1630: the printer profile's Change… dialog.
    pub profile_change_open: bool,
    /// White ink: run and interval fields (see the `W_*` indices).
    pub white_fields: [NumberFieldState; 4],
    /// White ink: an out-of-range value typed into a field (shown with an
    /// error; the saved setting keeps its value).
    pub white_bad: [Option<f64>; 4],
    /// Settings › M1630: the profile's values shown ("Details…").
    pub profile_details: bool,
    /// Screenshot scenes: show only this part of a merged page (the waste
    /// bottle without scrolling past the rest of Maintenance).
    pub scene_section: Option<Page>,
}

/// Headless review only: `OPENDTF_THEME=light … --snap … --scene NAME`
/// renders any scene in the light theme.
fn snap_theme() -> Option<Theme> {
    let snap = std::env::args().any(|a| a.starts_with("--snap"));
    match std::env::var("OPENDTF_THEME").ok()?.as_str() {
        "light" if snap => Some(Theme::Light),
        "dark" if snap => Some(Theme::Dark),
        _ => None,
    }
}

impl Default for PrefsUi {
    fn default() -> Self {
        Self {
            prefs: Prefs {
                theme: snap_theme().unwrap_or_default(),
                ..Prefs::default()
            },
            open: false,
            page: Page::default(),
            query: rune::TextEdit::new(""),
            fields: std::array::from_fn(|_| NumberFieldState::new(None)),
            select: None,
            sys_edit: None,
            ports_open: false,
            profile_change_open: false,
            white_fields: std::array::from_fn(|_| NumberFieldState::new(None)),
            white_bad: [None; 4],
            profile_details: false,
            scene_section: None,
        }
    }
}

/// Field indices.
pub const F_ROLL_W: usize = 0;
pub const F_SHEET_W: usize = 1;
pub const F_SHEET_H: usize = 2;
pub const F_MARGIN: usize = 3;
pub const F_GAP: usize = 4;
/// Grid spacing (display units) and its subdivisions.
pub const F_GRID: usize = 5;
pub const F_GRID_DIV: usize = 6;

impl State {
    /// Apply the defaults to the current (new) sheet: media, start margin,
    /// gap, units and rulers.
    pub fn apply_prefs_defaults(&mut self) {
        let p = self.prefs.prefs.clone();
        // One undo step ("Undo Apply defaults") when applied to a sheet.
        self.sheet_batch("Apply defaults", |s| {
            s.media = p.media;
            s.set_media(|_| {});
            s.set_print(|pr| {
                pr.margin_mm = p.margin_mm;
                pr.speed = p.print_speed;
                pr.inflate_px = p
                    .inflate_px
                    .clamp(-crate::choke::INFLATE_MAX, crate::choke::INFLATE_MAX);
            });
            s.spacing_mm = p.gap_mm;
        });
        self.rulers = p.rulers;
        self.set_inch(p.inch);
        self.sync_prefs_fields();
    }

    /// Launch: load the preferences, apply the defaults and (if asked) open
    /// the last project. `dir` = the settings folder.
    pub fn init_prefs(&mut self, dir: &Path) {
        let (p, first) = Prefs::launch(dir);
        self.prefs.prefs = p;
        // Windows: whether OpenDTF's driver is already staged (Printer tools).
        #[cfg(not(test))]
        crate::driver::set_staged(self.prefs.prefs.driver_staged);
        if first == FirstLaunch::Ask {
            // A fresh install: the onboarding (its first step answers the
            // old welcome's question). People who update never see it.
            self.welcome = Some(true);
            self.open_onboarding_first();
        }
        self.apply_prefs_defaults();
        self.settle_sheet();
        self.push_keep_alive();
        if self.prefs.prefs.open_last
            && self.project.recovery.is_none()
            && let Some(last) = self.project.recent.first().cloned().filter(|p| p.exists())
        {
            self.open_project(&last);
        }
    }

    pub fn open_prefs(&mut self) {
        self.prefs.open = true;
        self.prefs.select = None;
        self.sync_prefs_fields();
    }

    /// Show a Settings page (from the sidebar or another window's link).
    pub fn prefs_open_page(&mut self, page: Page) {
        // Design only: a printer page (a link from elsewhere) shows the
        // Printer tools page, where they're turned on.
        let page = if page.is_printer() && !self.printer_tools() {
            Page::PrinterTools
        } else {
            page
        };
        self.prefs.page = page;
        self.prefs.select = None;
        if page.canonical() == Page::Costs {
            self.pricing_seen();
        }
        if page.canonical() == Page::Media {
            self.shirt.error = None;
            self.sync_shirt_fields(true);
        }
    }

    /// ↑ / ↓ in the sidebar: the previous or next page the search shows.
    pub fn prefs_step(&mut self, d: i32) {
        let pages = pages_for(&self.prefs.query.text, self.printer_tools());
        if pages.is_empty() {
            return;
        }
        let next = self.prefs.page.canonical().step(&pages, d);
        self.prefs_open_page(next);
    }

    /// The search changed: keep the open page if it still matches, else show
    /// the first match.
    pub fn prefs_query_changed(&mut self) {
        let pages = pages_for(&self.prefs.query.text, self.printer_tools());
        if let Some(first) = pages.first()
            && !pages.contains(&self.prefs.page.canonical())
        {
            self.prefs_open_page(*first);
        }
    }

    pub fn close_prefs(&mut self) {
        self.prefs.open = false;
        self.m1630_details = false;
        self.prefs.select = None;
    }

    /// Change the preferences and save them.
    /// Change and save preferences the scheduler keeps (times, history),
    /// leaving the Settings fields being edited alone.
    pub fn set_prefs_quiet(&mut self, f: impl FnOnce(&mut Prefs)) {
        f(&mut self.prefs.prefs);
        if let Some(dir) = self.project.dir.clone()
            && let Err(e) = self.prefs.prefs.save(&dir)
        {
            self.message = Some(format!("Couldn't save preferences: {e}"));
        }
    }

    pub fn set_prefs(&mut self, f: impl FnOnce(&mut Prefs)) {
        f(&mut self.prefs.prefs);
        // The sheet prints at the printer's print start.
        let m = self.prefs.prefs.margin_mm;
        if self.print.margin_mm != m {
            self.set_print(|p| p.margin_mm = m);
        }
        // The printer, its tools or its print start may have changed.
        self.refresh_roll();
        self.push_keep_alive();
        self.sync_prefs_fields();
        if let Some(dir) = self.project.dir.clone()
            && let Err(e) = self.prefs.prefs.save(&dir)
        {
            self.message = Some(format!("Couldn't save preferences: {e}"));
        }
    }

    /// Tell the printer service whether to keep the panel alive and whether
    /// the Film Cutting Switch may cut; and the print worker and the service
    /// the white-ink timing (the service sends a new one to a started, idle
    /// printer, [`crate::device`]).
    pub(crate) fn push_keep_alive(&mut self) {
        let white = self.prefs.prefs.white_ink.timing();
        crate::print::set_white_ink(white);
        let model = self.active_model();
        crate::print::set_model(model);
        if let Ok(mut d) = self.device.lock() {
            d.model = model;
            d.keep_alive = self.prefs.prefs.keep_alive;
            d.manual_cutter = self.prefs.prefs.manual_cutter;
            d.fast_startup = self.prefs.prefs.fast_startup;
            d.white_kick = self.prefs.prefs.white_kick;
            d.white_ink = white;
        }
    }

    /// A white-ink field was committed: an allowed value is saved (and sent
    /// to the printer when it is started and idle); anything else is shown
    /// as an error and the setting keeps its value.
    pub fn commit_white_field(&mut self, i: usize, v: Option<f64>) {
        let i = i.min(W_LOOP_EVERY);
        match v.filter(|v| v.is_finite()) {
            Some(v) if white_value_ok(i, v) => {
                self.prefs.white_bad[i] = None;
                self.set_prefs(|p| white_set(&mut p.white_ink, i, v as u16));
            }
            Some(v) => {
                self.prefs.white_bad[i] = Some(v);
                self.prefs.white_fields[i].set_value(Some(v));
            }
            None => {
                self.prefs.white_bad[i] = None;
                self.sync_prefs_fields();
            }
        }
    }

    /// "Reset to Lancelot defaults".
    pub fn reset_white_ink(&mut self) {
        self.prefs.white_bad = [None; 4];
        self.set_prefs(|p| p.white_ink = WhiteInk::default());
    }

    /// A card's "Reset": its two values back to the Lancelot default
    /// (`stir` = Stirring, else Circulation), applied like any change.
    pub fn reset_white_card(&mut self, stir: bool) {
        let fields = if stir {
            [W_STIR_FOR, W_STIR_EVERY]
        } else {
            [W_LOOP_FOR, W_LOOP_EVERY]
        };
        for i in fields {
            self.prefs.white_bad[i] = None;
        }
        let d = WhiteInk::default();
        self.set_prefs(|p| {
            for i in fields {
                white_set(&mut p.white_ink, i, white_get(&d, i));
            }
        });
    }

    /// Double-click on a field's label ("Run" / "every"): that one value
    /// back to its Lancelot default.
    pub fn reset_white_value(&mut self, i: usize) {
        let i = i.min(W_LOOP_EVERY);
        self.prefs.white_bad[i] = None;
        let d = white_get(&WhiteInk::default(), i);
        self.set_prefs(|p| white_set(&mut p.white_ink, i, d));
    }

    /// Both cards are at the Lancelot defaults (nothing to reset).
    pub fn white_ink_at_defaults(&self) -> bool {
        let w = &self.prefs.prefs.white_ink;
        !w.stir_changed()
            && !w.circulate_changed()
            && self.prefs.white_bad.iter().all(Option::is_none)
    }

    /// The white-ink status line: `(sent, text)`; `sent` = the printer has
    /// the current setting (green), else it goes out later (amber).
    pub fn white_ink_status(&self) -> (bool, String) {
        let want = self.prefs.prefs.white_ink.timing();
        let link = self.link.clone();
        let sent = self.device.lock().ok().and_then(|d| d.white_sent);
        match sent {
            Some((t, at)) if t == want && link == crate::device::Link::Ready => (
                true,
                format!("Sent to the printer at {}", crate::queue::clock(at)),
            ),
            _ if link == crate::device::Link::Ready => (
                false,
                "Saved. Sent to the printer when the current job or move finishes.".into(),
            ),
            _ => (
                false,
                "Saved. Sent to the printer when it next starts up.".into(),
            ),
        }
    }

    /// The printer service turned the fast start-up off after it failed:
    /// save that, so the standard start-up runs next time. `true` if so.
    pub fn take_fast_startup_failure(&mut self) -> bool {
        let failed = self
            .device
            .lock()
            .map(|mut d| std::mem::take(&mut d.fast_failed))
            .unwrap_or(false);
        if failed {
            self.set_prefs(|p| p.fast_startup = false);
            self.message = Some(crate::device::FAST_FAILED.into());
        }
        failed
    }

    pub fn sync_prefs_fields(&mut self) {
        let p = &self.prefs.prefs;
        let len = |mm: f32| Some(self.to_unit(mm) as f64);
        let vals = [
            len(p.media.roll_custom_mm),
            len(p.media.sheet_custom[0]),
            len(p.media.sheet_custom[1]),
            Some(p.margin_mm as f64),
            len(p.gap_mm),
            len(p.snap.grid_step_mm(self.inch)),
            Some(p.snap.grid_div.clamp(1, 20) as f64),
        ];
        for (f, v) in self.prefs.fields.iter_mut().zip(vals) {
            if !f.is_focused() && !f.is_scrubbing() {
                f.set_value(v.map(|v| (v * 100.0).round() / 100.0));
            }
        }
        let w = p.white_ink;
        for (i, f) in self.prefs.white_fields.iter_mut().enumerate() {
            if self.prefs.white_bad[i].is_none() && !f.is_focused() && !f.is_scrubbing() {
                f.set_value(Some(white_get(&w, i) as f64));
            }
        }
        self.sync_shirt_fields(false);
    }

    /// A Preferences field was committed (see the `F_*` indices).
    pub fn commit_prefs_field(&mut self, i: usize, v: Option<f64>) {
        let Some(v) = v.filter(|v| v.is_finite()) else {
            self.sync_prefs_fields();
            return;
        };
        let mm = self.from_unit(v as f32);
        let inch = self.inch;
        self.set_prefs(|p| match i {
            F_GRID => {
                let mm = mm.clamp(1.0, 1000.0);
                // The units' default stays "auto" (1 in / 25 mm).
                p.snap.grid_mm =
                    (mm != p.snap.grid_step_mm(inch) || p.snap.grid_mm.is_some()).then_some(mm);
            }
            F_GRID_DIV => p.snap.grid_div = (v.round() as u32).clamp(1, 20),
            F_ROLL_W => p.media.roll_custom_mm = mm.max(10.0),
            F_SHEET_W => p.media.sheet_custom[0] = mm.max(10.0),
            F_SHEET_H => p.media.sheet_custom[1] = mm.max(10.0),
            F_MARGIN => p.margin_mm = (v as f32).clamp(0.0, 150.0),
            _ => p.gap_mm = mm.clamp(0.0, 100.0),
        });
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn search_moves_off_a_hidden_page_and_steps_within_matches() {
        let mut s = State::default();
        s.open_prefs();
        assert_eq!(s.prefs.page, Page::General);
        s.prefs.query = rune::TextEdit::new("flush");
        s.prefs_query_changed();
        assert_eq!(s.prefs.page, Page::Maintenance);
        s.prefs.query = rune::TextEdit::new("clean");
        s.prefs_query_changed();
        assert_eq!(
            s.prefs.page,
            Page::Maintenance,
            "a page that still matches stays"
        );
        s.prefs.query = rune::TextEdit::new("");
        s.prefs_step(1);
        assert_eq!(
            s.prefs.page,
            Page::Costs,
            "after Maintenance (which holds Schedule and Ink & waste now)"
        );
        s.prefs_step(-1);
        assert_eq!(s.prefs.page, Page::Maintenance);
        s.prefs_step(-1);
        assert_eq!(s.prefs.page, Page::Calibration);
        // A link to a merged page lands on the page that holds it.
        s.prefs_open_page(Page::Schedule);
        assert_eq!(s.prefs.page.canonical(), Page::Maintenance);
        s.prefs.select = Some("prefs-autosave");
        s.prefs_open_page(Page::General);
        assert_eq!(s.prefs.select, None);
    }

    #[test]
    fn every_setting_is_findable_on_its_page() {
        // Each user-facing Prefs field, and a word on the page that holds it.
        let place: &[(&str, Page, &str)] = &[
            ("media", Page::Media, "roll"),
            ("margin_mm", Page::Calibration, "start margin"),
            ("gap_mm", Page::Media, "gap"),
            ("print_speed", Page::PrintDefaults, "print speed"),
            ("inch", Page::General, "units"),
            ("theme", Page::Appearance, "theme"),
            ("autosave_secs", Page::General, "autosave"),
            ("rulers", Page::General, "rulers"),
            ("open_last", Page::General, "open the last project"),
            ("keep_alive", Page::Panel, "panel"),
            ("manual_cutter", Page::Panel, "manual cutter"),
            ("fast_startup", Page::Connection, "fast head start-up"),
            (
                "clean_every_passes",
                Page::Maintenance,
                "clean during long prints",
            ),
            (
                "passes_since_clean",
                Page::Maintenance,
                "passes since last clean",
            ),
            ("bidi_adjust", Page::Calibration, "two-way alignment"),
            ("check_updates", Page::Updates, "check for updates"),
            (
                "auto_install",
                Page::Updates,
                "install updates automatically",
            ),
            ("snap", Page::General, "grid"),
            ("white_ink", Page::InkWaste, "stirring"),
            ("white_ink", Page::InkWaste, "circulation"),
            ("maint_schedule_on", Page::Schedule, "scheduled maintenance"),
            ("maint_schedules", Page::Schedule, "schedule"),
            ("maint_history", Page::Schedule, "maintenance history"),
            ("usb_ports", Page::Connection, "usb ports"),
            ("white_kick", Page::InkWaste, "after start-up"),
            ("daily_offer", Page::Schedule, "first connect"),
            ("keep_awake", Page::Schedule, "awake"),
            ("waste", Page::InkWaste, "waste ink bottle"),
        ];
        // Each old page lives on a page of its own or inside the page that
        // holds it now (Appearance in General, Schedule in Maintenance…).
        for (field, page, word) in place {
            assert!(
                pages_for(word, true).contains(&page.canonical()),
                "{field}: searching {word:?} should find {page:?} (on {:?})",
                page.canonical()
            );
        }
    }

    use super::*;
    use crate::media::MediaKind;
    use crate::project::tests::temp_dir;

    fn custom() -> Prefs {
        Prefs {
            media: Media {
                kind: MediaKind::Sheet,
                sheet_preset: 0,
                ..Media::default()
            },
            margin_mm: 80.0,
            print_speed: opendtf_protocol::pass::PrintSpeed::Medium,
            printer_model: Some(opendtf_protocol::model::PrinterModel::Original),
            profile_confirmed: None,
            inflate_px: -3,
            inch: false,
            gap_mm: 3.0,
            theme: Theme::Light,
            autosave_secs: 300,
            rulers: false,
            open_last: true,
            keep_alive: false,
            manual_cutter: true,
            fast_startup: true,
            fast_default_applied: true,
            clean_every_passes: 800,
            passes_since_clean: 123,
            bidi_adjust: [0, -7, 4],
            recent_colors: vec![[1, 2, 3], [250, 0, 9]],
            swatches: vec![[16, 32, 64]],
            recent_shirts: vec![[0x2e, 0x4a, 0x6b]],
            lpi_held: Some(45.0),
            check_updates: false,
            update_checked_at: 1_800_000_000,
            update_latest: Some(crate::update::Release {
                tag: "v1.0.1".into(),
                html_url: "https://example.invalid/v1.0.1".into(),
                dmg_url: Some("https://example.invalid/a.dmg".into()),
                exe_url: None,
                ..Default::default()
            }),
            update_skip: "v1.0.0".into(),
            auto_install: false,
            update_installing: Some(crate::updater::Installing {
                from: "1.4.0".into(),
                tag: "v1.4.1".into(),
                notes: "- Faster".into(),
                html_url: "https://example.invalid/v1.4.1".into(),
            }),
            snap: crate::snap::SnapPrefs {
                enabled: false,
                grid: true,
                show_grid: true,
                grid_mm: Some(10.0),
                ..Default::default()
            },
            hot_folder: crate::hotfolder::HotFolder {
                on: true,
                folder: Some("/tmp/hot".into()),
                layout: crate::hotfolder::Layout::PerFile,
                move_done: false,
            },
            white_ink: WhiteInk {
                stir_for_s: 45,
                stir_every_min: 20,
                circulate_for_s: 90,
                circulate_every_min: 720,
            },
            export: crate::export::ExportPrefs {
                mode: crate::export::Mode::Gang,
                format: opendtf_rip::export::Format::Tiff,
                dpi: 600,
                each_file: true,
                sheet: crate::export::Sheet::Custom,
                custom_mm: 400.0,
                gap_mm: 3.175,
            },
            pricing: crate::pricing::Pricing {
                mode: crate::pricing::Mode::Markup,
                show_in_status: true,
                seen: true,
                ..Default::default()
            },
            proof: crate::proof::ProofPrefs {
                shop: "Sample Shop".into(),
                placement: crate::proof::Placement::LeftChest,
                ..Default::default()
            },
            printer_tools: false,
            printer_tools_applied: true,
            driver_staged: true,
            grid_default_applied: true,
            far_guard_notice_done: true,
            add_more_hint_done: false,
            shirt_sizes: crate::shirt::ShirtSizes {
                groups: vec![crate::shirt::ShirtGroup {
                    name: "Hoodie".into(),
                    sizes: vec![crate::shirt::ShirtSize {
                        name: "Hoodie L".into(),
                        w_mm: 280.0,
                        h_mm: 300.0,
                    }],
                }],
            },
            size_order_nest: false,
            maint_schedule_on: true,
            maint_schedules: vec![crate::schedule::Schedule {
                when: crate::schedule::When::Every { hours: 8 },
                heads_up: false,
                last_slot: 1_800_000_000,
                ..Default::default()
            }],
            maint_history: vec![crate::schedule::HistoryEntry {
                at: 1_800_000_100,
                what: "Scheduled: Head clean".into(),
                outcome: crate::schedule::Outcome::Done,
                note: String::new(),
            }],
            last_print_end: 1_799_000_000,
            last_printer_activity: 1_799_000_500,
            usb_ports: crate::usb_ports::UsbPorts {
                on: true,
                roles: vec![crate::usb_ports::PortRole {
                    path: "PCIROOT(0)#USB(7)".into(),
                    label: "Port 7".into(),
                    use_for: crate::usb_ports::PortUse::OpenDtf,
                }],
                new_port: crate::usb_ports::NewPort::Colorbox,
            },
            white_kick: false,
            daily_offer: false,
            daily_offered: 1_798_000_000,
            keep_awake: false,
            window: Some(crate::window_fit::SavedWindow {
                position: (-1200, 40),
                size: (1600, 1000),
                scale: 1.5,
                maximized: true,
                full_screen: false,
                restore: Some(((-1100, 80), (1400, 900))),
                display: Some(((-1920, 0), (1920, 1080))),
            }),
            waste: crate::waste::Waste {
                since: 1_798_000_000,
                cleans: 3,
                pump_s: 54.9,
                rate: Some(0.001),
                learned: 1,
                ..Default::default()
            },
            sys_printers: vec![crate::sysprint::SysPrinter::new("EPSON ET-2800 Series")],
            escp_printers: vec![crate::escp_ui::EscpPrinter {
                id: "epson-et2800-1".into(),
                profile: "epson-et2800".into(),
                name: "EPSON ET-2800 Series".into(),
                wifi: Some(crate::escp_ui::WifiConn {
                    ip: "192.168.1.72".into(),
                    found_as: "EPSON ET-2800 Series".into(),
                    typed: false,
                }),
                usb: true,
                use_usb: false,
                mirror: false,
                paper: String::new(),
                ink: String::new(),
            }],
        }
    }

    #[test]
    fn the_grid_is_on_for_new_prefs_and_turned_on_once_for_old_ones() {
        // New preferences: the grid shows, snapping to it stays off.
        let p = Prefs::default();
        assert!(p.snap.show_grid);
        assert!(!p.snap.grid);
        assert!(p.grid_default_applied);
        // A 1.4 file with the grid off: on once, and saved.
        let dir = temp_dir("grid-default");
        std::fs::write(
            Prefs::path(&dir),
            r#"{"version":1,"snap":{"show_grid":false,"grid":false},"fast_default_applied":true,"printer_tools_applied":true}"#,
        )
        .unwrap();
        let (mut p, _) = Prefs::launch(&dir);
        assert!(p.snap.show_grid, "turned on once");
        assert!(!p.snap.grid, "snapping to the grid isn't");
        assert!(p.grid_default_applied);
        assert!(Prefs::load(&dir).grid_default_applied, "saved");
        // Turned off afterwards: it stays off.
        p.snap.show_grid = false;
        p.save(&dir).unwrap();
        let (q, _) = Prefs::launch(&dir);
        assert!(!q.snap.show_grid);
        // Already applied: not changed.
        let mut r = Prefs {
            snap: crate::snap::SnapPrefs {
                show_grid: false,
                ..Default::default()
            },
            ..Prefs::default()
        };
        assert!(!r.apply_one_time_defaults());
        assert!(!r.snap.show_grid);
    }

    #[test]
    fn a_file_with_a_key_this_build_lacks_still_loads() {
        // A file from a build with View › Overview: the key is ignored.
        let p: Prefs = serde_json::from_str(r#"{"overview":false,"rulers":false}"#).unwrap();
        assert!(!p.rulers);
    }

    #[test]
    fn the_staged_driver_is_remembered() {
        // Older files: not staged.
        let old: Prefs = serde_json::from_str(r#"{"version":1}"#).unwrap();
        assert!(!old.driver_staged);
        let dir = temp_dir("staged");
        let p = Prefs {
            driver_staged: true,
            ..Prefs::default()
        };
        p.save(&dir).unwrap();
        assert!(Prefs::launch(&dir).0.driver_staged);
    }

    /// Every file in a fresh settings folder (by name).
    fn names(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }

    #[test]
    fn a_new_install_asks_about_the_printer_tools() {
        let dir = temp_dir("first-new");
        let (p, first) = Prefs::launch(&dir);
        assert_eq!(first, FirstLaunch::Ask);
        assert!(p.printer_tools, "Yes is preselected");
        assert!(names(&dir).is_empty(), "nothing saved until answered");
        // Through the app: the welcome dialog is up, Yes chosen.
        let mut s = State::default();
        s.project.dir = Some(dir.clone());
        s.init_prefs(&dir);
        assert_eq!(s.welcome, Some(true));
        assert!(s.onboard.is_some(), "a fresh install gets the onboarding");
        assert!(s.modal_open(), "the welcome dialog is modal");
        s.onboard = None;
        // "No, I only design and export", Continue: saved, never asked again.
        s.welcome = Some(false);
        s.answer_welcome();
        assert_eq!(s.welcome, None);
        assert!(!s.prefs.prefs.printer_tools);
        let (p, first) = Prefs::launch(&dir);
        assert_eq!(first, FirstLaunch::Existing);
        assert!(!p.printer_tools, "the answer sticks");
        let mut again = State::default();
        again.init_prefs(&dir);
        assert_eq!(again.welcome, None, "shown once");
        assert!(again.onboard.is_none(), "never again on its own");
    }

    #[test]
    fn existing_preferences_keep_the_printer_tools_on_without_asking() {
        // A 1.2 file: no printer_tools, no marker.
        let dir = temp_dir("first-old");
        std::fs::write(
            dir.join(FILE),
            r#"{"version":1,"theme":"light","fast_startup":true,"fast_default_applied":true}"#,
        )
        .unwrap();
        let (p, first) = Prefs::launch(&dir);
        assert_eq!(first, FirstLaunch::Existing);
        assert!(p.printer_tools && p.printer_tools_applied);
        assert_eq!(p.theme, Theme::Light, "the rest as saved");
        // Persisted: the file now says so.
        let v: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join(FILE)).unwrap()).unwrap();
        assert_eq!(v["printer_tools"], true);
        assert_eq!(v["printer_tools_applied"], true);
        let mut s = State::default();
        s.init_prefs(&dir);
        assert_eq!(s.welcome, None, "never asked");
        assert!(
            s.onboard.is_none(),
            "people who update never see the onboarding"
        );
        assert!(s.printer_tools());
        // Turned off later: it stays off.
        let mut p = p;
        p.printer_tools = false;
        p.save(&dir).unwrap();
        assert!(!Prefs::launch(&dir).0.printer_tools);
        // Any earlier use counts, even without a preferences file.
        for f in ["recent-projects.txt", "startup.log", "prices.json"] {
            let d = temp_dir("first-used");
            std::fs::write(d.join(f), b"x").unwrap();
            assert_eq!(Prefs::launch(&d).1, FirstLaunch::Existing, "{f}");
            assert!(Prefs::launch(&d).0.printer_tools, "{f}");
        }
        let d = temp_dir("first-queue");
        std::fs::create_dir_all(d.join(crate::queue::DIR)).unwrap();
        assert_eq!(Prefs::launch(&d).1, FirstLaunch::Existing);
    }

    #[test]
    fn the_installers_answer_is_applied_once_and_never_asked() {
        for on in [false, true] {
            let dir = temp_dir("first-installer");
            std::fs::write(
                dir.join(FIRST_RUN_FILE),
                format!(r#"{{"printer_tools": {on}}}"#),
            )
            .unwrap();
            let mut s = State::default();
            s.init_prefs(&dir);
            assert_eq!(s.welcome, None, "the installer answered");
            assert_eq!(s.prefs.prefs.printer_tools, on);
            assert!(!dir.join(FIRST_RUN_FILE).exists(), "consumed");
            assert!(dir.join(FILE).is_file(), "saved");
            assert_eq!(
                Prefs::launch(&dir),
                (s.prefs.prefs.clone(), FirstLaunch::Existing)
            );
        }
        // An upgrade: the installer's file never changes a saved setting.
        let dir = temp_dir("first-upgrade");
        let p = Prefs {
            printer_tools: true,
            ..Prefs::default()
        };
        p.save(&dir).unwrap();
        std::fs::write(dir.join(FIRST_RUN_FILE), r#"{"printer_tools": false}"#).unwrap();
        let (p, first) = Prefs::launch(&dir);
        assert_eq!(first, FirstLaunch::Existing);
        assert!(p.printer_tools);
        assert!(!dir.join(FIRST_RUN_FILE).exists(), "removed all the same");
    }

    #[test]
    fn a_damaged_installer_file_is_ignored_and_the_app_asks() {
        for bad in [
            &b"{not json"[..],
            br#"{"printer_tools": "yes"}"#,
            br#"{}"#,
            b"",
            &[0xff, 0xfe, 0x00],
        ] {
            let dir = temp_dir("first-bad");
            std::fs::write(dir.join(FIRST_RUN_FILE), bad).unwrap();
            let (p, first) = Prefs::launch(&dir);
            assert_eq!(first, FirstLaunch::Ask, "{bad:?}");
            assert!(p.printer_tools);
            assert!(!dir.join(FIRST_RUN_FILE).exists(), "removed");
        }
        assert_eq!(take_first_run(&temp_dir("first-none")), None);
        // What install.ps1 and the setup .exe write, with or without a BOM.
        for (text, want) in [
            (&br#"{"printer_tools": false}"#[..], false),
            (b"\xEF\xBB\xBF{\"printer_tools\": true}", true),
        ] {
            let dir = temp_dir("first-ps1");
            std::fs::write(dir.join(FIRST_RUN_FILE), text).unwrap();
            assert_eq!(take_first_run(&dir).map(|f| f.printer_tools), Some(want));
        }
    }

    #[test]
    fn the_installers_printer_model_is_applied_on_a_new_install() {
        use opendtf_protocol::model::PrinterModel;
        // install.ps1 1.8.5: which printer, so the app asks nothing.
        for (text, tools, model) in [
            (
                r#"{"printer_tools": true, "printer_model": "m1630-pro"}"#,
                true,
                Some(PrinterModel::Pro),
            ),
            (
                r#"{"printer_tools": true, "printer_model": "m1630"}"#,
                true,
                Some(PrinterModel::Original),
            ),
            (r#"{"printer_tools": false}"#, false, None),
            // The setup .exe and older installers: no model, asked later.
            (r#"{"printer_tools": true}"#, true, None),
            // An unknown model is ignored (asked later), never guessed.
            (
                r#"{"printer_tools": true, "printer_model": "x9000"}"#,
                true,
                None,
            ),
            // No printer tools: a model is never set.
            (
                r#"{"printer_tools": false, "printer_model": "m1630"}"#,
                false,
                None,
            ),
        ] {
            let dir = temp_dir("first-model");
            std::fs::write(dir.join(FIRST_RUN_FILE), text).unwrap();
            let mut s = State::default();
            s.init_prefs(&dir);
            assert_eq!(s.welcome, None, "the installer answered: {text}");
            assert_eq!(s.prefs.prefs.printer_tools, tools, "{text}");
            assert_eq!(s.prefs.prefs.printer_model, model, "{text}");
            if model == Some(PrinterModel::Original) {
                assert!(
                    (s.prefs.prefs.margin_mm - 92.0).abs() < 0.01,
                    "the M1630's start"
                );
                assert!((s.print.margin_mm - 92.0).abs() < 0.01, "on the sheet too");
                assert!(!s.model_ask_open(), "never asked which printer");
            }
            // Saved: the next launch is an existing install with the same.
            let (p, first) = Prefs::launch(&dir);
            assert_eq!(first, FirstLaunch::Existing);
            assert_eq!(p.printer_model, model, "{text}");
        }
    }

    #[test]
    fn prefs_round_trip() {
        let dir = temp_dir("prefs");
        let p = custom();
        p.save(&dir).unwrap();
        assert_eq!(Prefs::load(&dir), p);
        // A missing file is the defaults; an old file missing keys too.
        assert_eq!(Prefs::load(&temp_dir("prefs-none")), Prefs::default());
        std::fs::write(Prefs::path(&dir), r#"{"theme":"system"}"#).unwrap();
        let old = Prefs::load(&dir);
        assert_eq!(old.theme, Theme::System);
        assert_eq!(old.margin_mm, Prefs::default().margin_mm);
        assert!(old.check_updates, "checks default to on");
        assert_eq!(old.update_latest, None);
        assert_eq!(Prefs::default().autosave(), Some(Duration::from_secs(120)));
        assert_eq!(
            Prefs {
                autosave_secs: 0,
                ..Prefs::default()
            }
            .autosave(),
            None
        );
    }

    #[test]
    fn damaged_or_newer_prefs_keep_the_alignment_and_the_pass_counter() {
        let dir = temp_dir("prefs-damaged");
        let p = custom();
        p.save(&dir).unwrap();
        // A good load leaves the last good copy.
        assert!(Prefs::load_checked(&dir).warning.is_none());
        assert!(crate::store::bak_path(&Prefs::path(&dir)).is_file());
        // One bad field: the rest stays, the bad file is kept.
        let mut v: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(Prefs::path(&dir)).unwrap()).unwrap();
        v["theme"] = "plaid".into();
        std::fs::write(Prefs::path(&dir), v.to_string()).unwrap();
        let l = Prefs::load_checked(&dir);
        assert_eq!(l.value.bidi_adjust, p.bidi_adjust);
        assert_eq!(l.value.passes_since_clean, p.passes_since_clean);
        assert_eq!(l.value.theme, p.theme, "from the last good copy");
        assert_eq!(l.value.hot_folder, p.hot_folder);
        assert_eq!(l.value.snap, p.snap);
        assert_eq!(l.value.white_ink, p.white_ink);
        assert!(l.warning.unwrap().contains("Preferences was damaged"));
        let bad = std::fs::read_dir(&dir).unwrap().flatten().any(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with("preferences.json.bad-")
        });
        assert!(bad);
        // Cut short: the last good copy.
        std::fs::write(Prefs::path(&dir), "{\"bidi_adjust\": [1, ").unwrap();
        let l = Prefs::load_checked(&dir);
        assert_eq!(l.value.bidi_adjust, p.bidi_adjust);
        assert_eq!(l.value.passes_since_clean, p.passes_since_clean);
        assert_eq!(l.value.white_ink, p.white_ink, "from the last good copy");
        // A damaged white-ink value keeps the other settings.
        v["white_ink"] = "fast".into();
        std::fs::write(Prefs::path(&dir), v.to_string()).unwrap();
        let l = Prefs::load_checked(&dir);
        assert_eq!(l.value.bidi_adjust, p.bidi_adjust);
        assert_eq!(l.value.white_ink, p.white_ink, "from the last good copy");
        v["white_ink"] = serde_json::to_value(p.white_ink).unwrap();
        // From a newer OpenDTF: kept aside before anything saves over it.
        v["version"] = 99.into();
        v["theme"] = serde_json::to_value(p.theme).unwrap();
        v["a_future_setting"] = true.into();
        std::fs::write(Prefs::path(&dir), v.to_string()).unwrap();
        let l = Prefs::load_checked(&dir);
        assert_eq!(l.value.bidi_adjust, p.bidi_adjust);
        assert_eq!(l.value.hot_folder, p.hot_folder);
        assert!(l.warning.unwrap().contains("newer version"));
        let kept = std::fs::read_to_string(dir.join("preferences.json.from-v99")).unwrap();
        assert!(kept.contains("a_future_setting"));
    }

    #[test]
    fn defaults_apply_to_new_sheets() {
        let mut s = State::default();
        s.prefs.prefs = custom();
        s.apply_prefs_defaults();
        assert_eq!(s.media.kind, MediaKind::Sheet);
        assert_eq!(s.roll_mm, 210.0); // A4 portrait
        assert_eq!(s.print.margin_mm, 80.0);
        assert_eq!(s.print.speed, opendtf_protocol::pass::PrintSpeed::Medium);
        assert_eq!(s.spacing_mm, 3.0);
        assert!(!s.inch && !s.rulers);
        // File → New starts from the defaults again.
        s.set_media(|m| m.kind = MediaKind::Roll);
        s.set_print(|p| p.margin_mm = 120.0);
        s.spacing_mm = 9.0;
        s.new_project();
        assert_eq!(s.media.kind, MediaKind::Sheet);
        assert_eq!(s.print.margin_mm, 80.0);
        assert_eq!(s.spacing_mm, 3.0);
        assert!(!s.is_dirty());
    }

    #[test]
    fn keep_alive_reaches_the_printer_service() {
        let mut s = State::default();
        s.set_prefs(|p| p.keep_alive = false);
        assert!(!s.device.lock().unwrap().keep_alive);
        s.set_prefs(|p| p.keep_alive = true);
        assert!(s.device.lock().unwrap().keep_alive);
        // The manual cutter is off unless switched on.
        assert!(!Prefs::default().manual_cutter);
        assert!(!s.device.lock().unwrap().manual_cutter);
        s.set_prefs(|p| p.manual_cutter = true);
        assert!(s.device.lock().unwrap().manual_cutter);
    }

    #[test]
    fn fast_startup_turns_on_once_for_existing_preferences() {
        let dir = std::env::temp_dir().join(format!("odtf-fast-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // A file from before 1.0: fast start-up off, no marker.
        std::fs::write(dir.join(FILE), r#"{"version":1,"fast_startup":false}"#).unwrap();
        let p = Prefs::load(&dir);
        assert!(p.fast_startup, "turned on once by the 1.0 default");
        assert!(p.fast_default_applied);
        // Turned off later (by hand or after a failure): it stays off.
        let mut p = p;
        p.fast_startup = false;
        p.save(&dir).unwrap();
        assert!(!Prefs::load(&dir).fast_startup, "a later choice sticks");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_failed_fast_startup_turns_the_setting_off_for_good() {
        let mut s = State::default();
        assert!(Prefs::default().fast_startup, "on by default since 1.0");
        s.set_prefs(|p| p.fast_startup = true);
        assert!(s.device.lock().unwrap().fast_startup);
        assert!(!s.take_fast_startup_failure());
        assert!(s.prefs.prefs.fast_startup);
        // The service reports a failed fast start-up.
        {
            let mut d = s.device.lock().unwrap();
            d.fast_startup = false;
            d.fast_failed = true;
        }
        assert!(s.take_fast_startup_failure());
        assert!(!s.prefs.prefs.fast_startup);
        assert!(!s.device.lock().unwrap().fast_startup);
        assert!(!s.device.lock().unwrap().fast_failed);
        assert_eq!(s.message.as_deref(), Some(crate::device::FAST_FAILED));
    }

    #[test]
    fn white_ink_defaults_load_and_old_files_get_lancelots() {
        let d = WhiteInk::default();
        assert_eq!(
            (
                d.stir_for_s,
                d.stir_every_min,
                d.circulate_for_s,
                d.circulate_every_min
            ),
            (60, 30, 60, 1438)
        );
        assert_eq!(d.timing(), WhiteTiming::default());
        assert!(!d.stir_changed() && !d.circulate_changed());
        // An old file without the key, or with only some of it.
        let dir = temp_dir("prefs-white");
        std::fs::write(Prefs::path(&dir), r#"{"theme":"light"}"#).unwrap();
        assert_eq!(Prefs::load(&dir).white_ink, d);
        std::fs::write(Prefs::path(&dir), r#"{"white_ink":{"stir_every_min":20}}"#).unwrap();
        let w = Prefs::load(&dir).white_ink;
        assert_eq!(w.stir_every_min, 20);
        assert_eq!(w.stir_for_s, 60);
        assert!(w.stir_changed() && !w.circulate_changed());
        // Out of range in the file: the Lancelot timing is what gets sent.
        let bad = WhiteInk {
            stir_for_s: 500,
            ..d
        };
        assert_eq!(bad.timing(), WhiteTiming::default());
        assert_eq!(fmt_minutes(30), "30 min");
        assert_eq!(fmt_minutes(60), "1 h");
        assert_eq!(fmt_minutes(1438), "23 h 58 min");
    }

    #[test]
    fn white_ink_fields_keep_invalid_values_out() {
        let mut s = State::default();
        s.open_prefs();
        assert!(white_value_ok(W_STIR_FOR, 10.0) && white_value_ok(W_LOOP_FOR, 120.0));
        assert!(!white_value_ok(W_STIR_FOR, 9.0) && !white_value_ok(W_LOOP_FOR, 121.0));
        assert!(white_value_ok(W_STIR_EVERY, 1.0) && white_value_ok(W_LOOP_EVERY, 1440.0));
        assert!(!white_value_ok(W_STIR_EVERY, 0.0) && !white_value_ok(W_LOOP_EVERY, 1441.0));
        assert!(!white_value_ok(W_STIR_FOR, 30.5));
        s.commit_white_field(W_STIR_EVERY, Some(20.0));
        assert_eq!(s.prefs.prefs.white_ink.stir_every_min, 20);
        assert_eq!(s.device.lock().unwrap().white_ink.stir_every_min, 20);
        // 200 s: refused, shown, the setting keeps 60 s.
        s.commit_white_field(W_LOOP_FOR, Some(200.0));
        assert_eq!(s.prefs.prefs.white_ink.circulate_for_s, 60);
        assert_eq!(s.prefs.white_bad[W_LOOP_FOR], Some(200.0));
        assert_eq!(s.prefs.white_fields[W_LOOP_FOR].value(), Some(200.0));
        // Another change doesn't wipe the error; a good value clears it.
        s.set_prefs(|p| p.rulers = false);
        assert_eq!(s.prefs.white_fields[W_LOOP_FOR].value(), Some(200.0));
        s.commit_white_field(W_LOOP_FOR, Some(90.0));
        assert_eq!(s.prefs.white_bad[W_LOOP_FOR], None);
        assert_eq!(s.prefs.prefs.white_ink.circulate_for_s, 90);
        s.reset_white_ink();
        assert_eq!(s.prefs.prefs.white_ink, WhiteInk::default());
        assert_eq!(s.prefs.white_fields[W_STIR_EVERY].value(), Some(30.0));
        // Not started: saved, sent at the next start-up.
        let (sent, line) = s.white_ink_status();
        assert!(!sent);
        assert_eq!(line, "Saved. Sent to the printer when it next starts up.");
    }

    #[test]
    fn white_ink_resets_per_card_per_value_and_for_the_page() {
        let mut s = State::default();
        s.open_prefs();
        assert!(s.white_ink_at_defaults(), "page reset greyed out");
        s.commit_white_field(W_STIR_EVERY, Some(20.0));
        s.commit_white_field(W_STIR_FOR, Some(45.0));
        s.commit_white_field(W_LOOP_EVERY, Some(600.0));
        assert!(!s.white_ink_at_defaults());
        // The Stirring card's Reset: only its two values.
        s.reset_white_card(true);
        let w = s.prefs.prefs.white_ink;
        assert!(!w.stir_changed());
        assert_eq!(w.circulate_every_min, 600);
        assert_eq!(s.device.lock().unwrap().white_ink, w.timing(), "applied");
        // Double-click on "every": that value only.
        s.commit_white_field(W_LOOP_FOR, Some(90.0));
        s.reset_white_value(W_LOOP_EVERY);
        let w = s.prefs.prefs.white_ink;
        assert_eq!((w.circulate_for_s, w.circulate_every_min), (90, 1438));
        assert_eq!(s.prefs.white_fields[W_LOOP_EVERY].value(), Some(1438.0));
        // A double-click also clears an invalid entry.
        s.commit_white_field(W_LOOP_FOR, Some(200.0));
        assert!(!s.white_ink_at_defaults());
        s.reset_white_value(W_LOOP_FOR);
        assert_eq!(s.prefs.white_bad[W_LOOP_FOR], None);
        assert!(s.white_ink_at_defaults());
        // The page reset.
        s.commit_white_field(W_STIR_FOR, Some(30.0));
        s.commit_white_field(W_LOOP_FOR, Some(30.0));
        s.reset_white_ink();
        assert!(s.white_ink_at_defaults());
    }

    #[test]
    fn fields_commit_in_display_units() {
        let mut s = State::default();
        s.set_inch(true);
        s.commit_prefs_field(F_GAP, Some(0.25));
        assert!((s.prefs.prefs.gap_mm - 6.35).abs() < 1e-3);
        s.commit_prefs_field(F_MARGIN, Some(500.0));
        assert_eq!(s.prefs.prefs.margin_mm, 150.0);
        s.commit_prefs_field(F_ROLL_W, Some(24.0));
        assert!((s.prefs.prefs.media.roll_custom_mm - 609.6).abs() < 1e-3);
    }
}
