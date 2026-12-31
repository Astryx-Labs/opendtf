//! Which printer this is: the M1630 Pro or the original M1630 (alpha). Both
//! look the same over USB, so the user says ("Which printer is this?" when
//! one first connects, or Settings › Printers › M1630). The model sets
//! the pump, the cutter and the print motion
//! ([`opendtf_protocol::model::PrinterModel`]).

use std::path::Path;

use opendtf_protocol::model::PrinterModel;
use opendtf_protocol::printers;

use crate::State;

/// Where loaded profile files are kept, inside the settings folder.
pub const PROFILE_DIR: &str = "profiles";

/// Load the profile files saved in the settings folder (before the
/// preferences, so a saved `file:<id>` model finds its profile). A file that
/// no longer passes its check is skipped, so its model asks again.
pub fn load_saved_profiles(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir.join(PROFILE_DIR)) else {
        return;
    };
    let mut files: Vec<_> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "toml"))
        .collect();
    files.sort();
    for f in files {
        let Ok(text) = std::fs::read_to_string(&f) else {
            continue;
        };
        if let Err(notes) = printers::load(&text, &f.display().to_string()) {
            crate::support::info(format!(
                "printer profile {} skipped: {}",
                f.display(),
                printers::report(&notes).trim().replace('\n', "; ")
            ));
        }
    }
}

/// What the model question offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    Model(PrinterModel),
    /// "My printer isn't listed": nothing is set, nothing moves.
    NotListed,
}

impl State {
    /// A loaded profile not yet confirmed for the printer.
    pub fn needs_confirm(&self, m: PrinterModel) -> bool {
        matches!(m, PrinterModel::Loaded(_))
            && self.prefs.prefs.profile_confirmed.as_deref() != Some(m.key())
    }

    /// The model the printer service and print worker drive: none until one
    /// is chosen, and none for a loaded profile until it's confirmed.
    pub fn active_model(&self) -> Option<PrinterModel> {
        self.prefs
            .prefs
            .printer_model
            .filter(|m| !self.needs_confirm(*m))
    }

    /// "I'm at the printer: use it" for a loaded profile.
    pub fn confirm_profile(&mut self) {
        self.profile_confirm_open = false;
        let Some(m) = self.prefs.prefs.printer_model else {
            return;
        };
        let key = m.key().to_string();
        crate::support::info(format!("printer profile confirmed: {key}"));
        let builtin = self.color_builtin();
        self.set_prefs(|p| p.profile_confirmed = Some(key));
        self.builtin_color_changed(builtin);
        self.message = Some(format!(
            "{} confirmed. Watch the first moves, the first head clean and the first print.",
            m.label()
        ));
    }

    pub fn profile_confirm_cancel(&mut self) {
        self.profile_confirm_open = false;
    }

    /// Settings › M1630 › Load a profile file…
    pub fn choose_profile_file(&mut self, tx: &mut rune::Tx) {
        let options = rune::FileDialogOptions {
            title: "Load a printer profile".into(),
            filters: vec![("Printer profile".into(), vec!["toml".into()])],
            ..Default::default()
        };
        tx.open_file(options, |s: &mut State, result, _| match result {
            Ok(Some(path)) => s.load_profile_file(&path),
            Ok(None) => {}
            Err(e) => s.message = Some(format!("File dialog failed: {e}")),
        });
    }

    /// Check a profile file, keep a copy in the settings folder and choose
    /// it. It is always Alpha and asks before its first move.
    pub fn load_profile_file(&mut self, path: &Path) {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) => {
                self.message = Some(format!("Couldn't read {}: {e}", path.display()));
                return;
            }
        };
        let (i, _) = match printers::load(&text, &path.display().to_string()) {
            Ok(v) => v,
            Err(notes) => {
                let first = notes
                    .iter()
                    .find_map(|n| match n {
                        printers::Note::Error(m) => Some(m.clone()),
                        _ => None,
                    })
                    .unwrap_or_default();
                self.message = Some(format!(
                    "That profile can't be used: {first}. Check it with opendtf profile check."
                ));
                return;
            }
        };
        let m = PrinterModel::Loaded(i as u16);
        // A copy in the settings folder, so it loads again next time.
        // (Never from tests or headless renders: they don't touch the real
        // settings folder.)
        if let Some(dir) = crate::project::settings_dir()
            && !cfg!(test)
            && !crate::headless()
        {
            let d = dir.join(PROFILE_DIR);
            let dest = d.join(format!("{}.toml", m.printer().id));
            let saved = std::fs::create_dir_all(&d).and_then(|_| std::fs::write(&dest, &text));
            if let Err(e) = saved {
                crate::support::info(format!("printer profile copy failed: {e}"));
            }
        }
        crate::support::info(format!("printer profile loaded: {}", m.key()));
        self.set_printer_model(m);
    }

    /// Show "Which printer is this?": a printer is on USB, no model is set,
    /// and the user hasn't put it off ("Not now") this session.
    pub fn model_ask_open(&self) -> bool {
        self.printer_tools()
            && self.prefs.prefs.printer_model.is_none()
            && self.usb.is_some()
            && !self.model_ask_dismissed
    }

    pub fn model_choose(&mut self, p: Pick) {
        self.model_pick = Some(p);
    }

    /// The question's pick: the M1630 Pro until another is chosen (most
    /// users have one; board 45).
    pub fn model_pick_or_default(&self) -> Pick {
        self.model_pick.unwrap_or(Pick::Model(PrinterModel::Pro))
    }

    /// "Use …" in the question.
    pub fn model_confirm(&mut self) {
        let pick = self.model_pick_or_default();
        self.model_pick = None;
        match Some(pick) {
            Some(Pick::Model(m)) => {
                self.set_printer_model(m);
                self.model_ask_dismissed = true;
            }
            Some(Pick::NotListed) => {
                self.model_ask_dismissed = true;
                self.message = Some(
                    "OpenDTF won't move this printer. Help › Support bundle and the user guide \
                     explain what to send so it can be added."
                        .into(),
                );
            }
            None => {}
        }
    }

    /// "Not now": stays connected; printing and maintenance are refused
    /// until a model is chosen.
    pub fn model_not_now(&mut self) {
        self.model_ask_dismissed = true;
        self.model_pick = None;
        self.message = Some(
            "Printing and maintenance wait until you choose the printer model (Settings › \
             Printers › M1630)."
                .into(),
        );
    }

    /// Change the printer model (Settings › M1630, or the question).
    /// Refused while the printer works. Switching also moves the print
    /// start to the new model's default if it was at the old one's, and
    /// turns the cutter off on a model without one.
    /// Re-render every item when the printer change brought another built-in
    /// color model (and it's in use: no printer profile loaded).
    fn builtin_color_changed(&mut self, before: opendtf_protocol::printers::ColorBuiltin) {
        if self.color_builtin() != before && self.color.printer.is_none() {
            for i in 0..self.items.len() {
                self.enqueue(i);
            }
            self.sheet_changed();
        }
    }

    pub fn set_printer_model(&mut self, m: PrinterModel) {
        let old = self.prefs.prefs.printer_model;
        if old == Some(m) {
            return;
        }
        if !self.idle() {
            self.message = Some("The printer is busy. Change the model when it's idle.".into());
            return;
        }
        let builtin = self.color_builtin();
        let old_margin = old.unwrap_or_default().default_margin_mm();
        let new_margin = m.default_margin_mm();
        let move_margin = (self.prefs.prefs.margin_mm - old_margin).abs() < 0.05;
        self.set_prefs(|p| {
            p.printer_model = Some(m);
            if move_margin {
                p.margin_mm = new_margin;
            }
            if !m.has_cutter() {
                p.manual_cutter = false;
            }
        });
        if move_margin && (self.print.margin_mm - old_margin).abs() < 0.05 {
            self.set_print(|pr| pr.margin_mm = new_margin);
        }
        if !m.has_cutter() && self.print.auto_cut {
            self.set_print(|pr| pr.auto_cut = false);
        }
        self.builtin_color_changed(builtin);
        self.refresh_roll();
        crate::support::info(format!("printer model: {}", m.key()));
        self.message = Some(if matches!(m, PrinterModel::Loaded(_)) {
            format!(
                "Printer profile: {} (Alpha, from a file). OpenDTF asks before its first move.",
                m.label()
            )
        } else if m.status() == printers::Status::Beta {
            format!(
                "Printer profile: {} (beta): tried by its owner, not yet tested by the OpenDTF \
                 team.",
                m.label()
            )
        } else if let (true, Some(t)) = (m.untested(), m.printer().status_text.clone()) {
            format!("Printer profile: {} (alpha). {t}", m.label())
        } else if m.untested() {
            format!(
                "Printer profile: {} (alpha). Not yet tried on a real {}: watch the first head \
                 clean and the first print, and measure the carriage travel (Settings › \
                 Calibration › Measure…) before printing wide.",
                m.label(),
                m.label()
            )
        } else {
            format!("Printer model: {}.", m.label())
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shop_profile(dir: &std::path::Path, id: &str) -> std::path::PathBuf {
        let text = include_str!("../../../profiles/lancelot-m1630-pro.toml")
            .replacen("id = \"m1630-pro\"", &format!("id = \"{id}\""), 1)
            .replacen("status = \"stable\"", "status = \"beta\"", 1);
        let f = dir.join(format!("{id}.toml"));
        std::fs::write(&f, text).unwrap();
        f
    }

    fn temp(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("opendtf-prof-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_loaded_profile_is_alpha_and_waits_for_confirmation() {
        let d = temp("load");
        let f = shop_profile(&d, "shop-a");
        let mut s = State::new();
        s.load_profile_file(&f);
        let m = s.prefs.prefs.printer_model.expect("chosen");
        assert!(matches!(m, PrinterModel::Loaded(_)));
        assert_eq!(m.key(), "file:shop-a");
        assert_eq!(
            m.status(),
            printers::Status::Alpha,
            "whatever the file says"
        );
        // Nothing drives it until confirmed.
        assert_eq!(s.active_model(), None);
        assert!(s.refuse_no_model());
        assert!(s.profile_confirm_open);
        s.confirm_profile();
        assert!(!s.profile_confirm_open);
        assert_eq!(s.active_model(), Some(m));
        assert!(!s.refuse_no_model());
        // A broken file is refused and changes nothing.
        let bad = d.join("bad.toml");
        std::fs::write(&bad, "[printer]\nid = \"x\"").unwrap();
        s.load_profile_file(&bad);
        assert_eq!(s.prefs.prefs.printer_model, Some(m));
        assert!(s.message.as_deref().unwrap_or("").contains("can't be used"));
    }

    #[test]
    fn saved_profile_files_load_before_the_preferences() {
        let d = temp("saved");
        std::fs::create_dir_all(d.join(PROFILE_DIR)).unwrap();
        shop_profile(&d.join(PROFILE_DIR), "shop-b");
        load_saved_profiles(&d);
        let p: crate::prefs::Prefs =
            serde_json::from_str(r#"{"printer_model": "file:shop-b"}"#).unwrap();
        let m = p.printer_model.expect("found its profile");
        assert_eq!(m.label(), "M1630 Pro");
        assert_eq!(m.status(), printers::Status::Alpha);
        // A file that's gone: ask again.
        let gone: crate::prefs::Prefs =
            serde_json::from_str(r#"{"printer_model": "file:never-loaded"}"#).unwrap();
        assert_eq!(gone.printer_model, None);
        // The built-in keys still mean the built-in profiles.
        let pro: crate::prefs::Prefs =
            serde_json::from_str(r#"{"printer_model": "m1630-pro"}"#).unwrap();
        assert_eq!(pro.printer_model, Some(PrinterModel::Pro));
        let orig: crate::prefs::Prefs =
            serde_json::from_str(r#"{"printer_model": "m1630"}"#).unwrap();
        assert_eq!(orig.printer_model, Some(PrinterModel::Original));
    }

    #[test]
    fn existing_preferences_load_as_the_pro_and_new_installs_ask() {
        // A file from before 1.8.4 has no field.
        let old: crate::prefs::Prefs = serde_json::from_str(r#"{"margin_mm": 105.0}"#).unwrap();
        assert_eq!(old.printer_model, Some(PrinterModel::Pro));
        // An explicit null (chosen later) stays unset; keys round-trip.
        let none: crate::prefs::Prefs = serde_json::from_str(r#"{"printer_model": null}"#).unwrap();
        assert_eq!(none.printer_model, None);
        let p = crate::prefs::Prefs {
            printer_model: Some(PrinterModel::Original),
            ..Default::default()
        };
        let back: crate::prefs::Prefs =
            serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(back.printer_model, Some(PrinterModel::Original));
        // A key from a newer OpenDTF: ask again.
        let newer: crate::prefs::Prefs =
            serde_json::from_str(r#"{"printer_model": "x9000"}"#).unwrap();
        assert_eq!(newer.printer_model, None);
    }

    #[test]
    fn without_a_model_printing_and_maintenance_are_refused_and_the_question_shows() {
        let mut s = State::new();
        s.prefs.prefs.printer_model = None;
        s.usb = Some(crate::device::SERIES_NAME.into());
        assert!(s.model_ask_open());
        assert!(s.refuse_printer_off());
        assert_eq!(s.printer_name(), crate::device::SERIES_NAME);
        s.model_not_now();
        assert!(!s.model_ask_open());
        assert!(s.refuse_printer_off(), "still refused after Not now");
        assert!(s.model_ask_open(), "asking again after a refusal");
        s.model_choose(Pick::Model(PrinterModel::Original));
        s.model_confirm();
        assert_eq!(s.prefs.prefs.printer_model, Some(PrinterModel::Original));
        assert!(!s.refuse_printer_off());
        assert_eq!(s.printer_name(), "M1630");
    }

    #[test]
    fn choosing_the_original_sets_its_print_start_and_turns_the_cutter_off() {
        let mut s = State::new();
        s.prefs.prefs.printer_model = Some(PrinterModel::Pro);
        s.prefs.prefs.margin_mm = 105.0;
        s.print.margin_mm = 105.0;
        s.print.auto_cut = true;
        s.prefs.prefs.manual_cutter = true;
        s.set_printer_model(PrinterModel::Original);
        assert_eq!(s.prefs.prefs.margin_mm, 92.0);
        assert_eq!(s.print.margin_mm, 92.0);
        assert!(!s.print.auto_cut && !s.prefs.prefs.manual_cutter);
        assert!(!s.auto_cut());
        // The job prints at one speed with the original's motion.
        s.print.speed = opendtf_protocol::pass::PrintSpeed::High;
        let w = s.job_weave();
        assert_eq!(w.model, PrinterModel::Original);
        assert_eq!(w.speed, opendtf_protocol::pass::PrintSpeed::Medium);
        // A margin the user changed stays.
        s.prefs.prefs.margin_mm = 100.0;
        s.set_printer_model(PrinterModel::Pro);
        assert_eq!(s.prefs.prefs.margin_mm, 100.0);
        assert_eq!(s.job_weave().model, PrinterModel::Pro);
    }

    /// The Print dialog's Speed row and the support log's job line show what
    /// the printer actually uses.
    #[test]
    fn the_dialog_and_the_log_show_the_printers_own_values() {
        use opendtf_protocol::pass::PrintSpeed;
        assert_eq!(
            crate::view::speed_text(PrinterModel::Pro, PrintSpeed::Medium),
            "Medium"
        );
        let one = crate::view::speed_text(PrinterModel::Original, PrintSpeed::Medium);
        assert!(one.contains("Wellprint"), "{one}");
        let mut s = State::new();
        let plan = crate::print::Plan::example(10);
        s.set_printer_model(PrinterModel::Pro);
        let line = s.job_log_line(&plan);
        assert!(
            line.contains("mirror on") && line.contains("feed 728091/18000"),
            "{line}"
        );
        assert!(line.contains("color Built-in M1630 Pro profile"), "{line}");
        s.set_printer_model(PrinterModel::Original);
        let line = s.job_log_line(&plan);
        assert!(
            line.contains("feed 6009/149") && line.contains("285.80 steps/mm"),
            "{line}"
        );
        assert!(line.contains("less white under darks off"), "{line}");
    }

    /// An upgrader: an M1630 Pro chosen, preferences from before 1.12.4
    /// (the far-guard notice unanswered), the far guard never adjusted.
    fn upgrader() -> Box<State> {
        crate::TEST_FAR_ADJUST.with(|c| c.set(0));
        let mut s = Box::new(State::new());
        s.set_printer_model(PrinterModel::Pro);
        s.prefs.prefs.far_guard_notice_done = false;
        s
    }

    /// The one-time far-guard notice shows to an upgrader, in the window.
    #[test]
    fn the_far_guard_notice_shows_to_an_upgrader() {
        let s = upgrader();
        assert!(s.far_guard_notice());
        let mut rt = rune::Runtime::new(
            *s,
            crate::view::view,
            (1440.0, 900.0),
            rune::Env::new(true, 1.0),
        );
        rt.frame(1.0 / 60.0);
        assert!(
            rt.elements()
                .into_iter()
                .any(|e| e.key.as_deref() == Some("far-guard-banner"))
        );
    }

    /// Never to a new install, while printing, or with no far guard.
    #[test]
    fn the_far_guard_notice_never_shows_to_new_installs_or_while_printing() {
        crate::TEST_FAR_ADJUST.with(|c| c.set(0));
        let mut s = Box::new(State::new());
        s.set_printer_model(PrinterModel::Pro);
        assert!(
            s.prefs.prefs.far_guard_notice_done && !s.far_guard_notice(),
            "new install"
        );
        let mut s = upgrader();
        s.print_flow = crate::PrintFlow::Preparing;
        assert!(!s.far_guard_notice(), "not while printing");
        let s = upgrader();
        crate::TEST_FAR_ADJUST.with(|c| c.set(-125));
        assert_eq!(s.far_guard_mm(), 0.0);
        assert!(!s.far_guard_notice(), "no far guard");
        crate::TEST_FAR_ADJUST.with(|c| c.set(0));
    }

    /// "Keep it" keeps 12.5 mm; "No far guard" sets this printer's to 0;
    /// either way it never shows again.
    #[test]
    fn the_far_guard_notice_buttons_write_their_answer() {
        let mut s = upgrader();
        s.far_guard_notice_keep();
        assert!(!s.far_guard_notice() && s.prefs.prefs.far_guard_notice_done);
        assert_eq!(s.far_guard_mm(), 12.5);
        let mut s = upgrader();
        s.far_guard_notice_none();
        assert_eq!(crate::TEST_FAR_ADJUST.with(|c| c.get()), -125);
        assert_eq!(s.far_guard_mm(), 0.0);
        assert!(!s.far_guard_notice() && s.prefs.prefs.far_guard_notice_done);
        crate::TEST_FAR_ADJUST.with(|c| c.set(0));
    }

    /// Drop sizes: offered at 720 × 1080; 2 by default on the Pro, 3 on the
    /// original (as Wellprint). 3 makes the mode SML (the Pro's own built-in,
    /// the original's usual one) and the dialog's "· 3 drops"; kept with the
    /// sheet; ignored where not offered.
    #[test]
    fn drop_sizes_are_offered_at_1080_three_by_default_on_the_original() {
        use opendtf_protocol::mode::{ML_720X1080, ML_720X1440, SML_720X1080};
        use opendtf_protocol::printers::ColorBuiltin;
        let mut s = State::new();
        s.set_printer_model(PrinterModel::Pro);
        assert!(!s.offers_three_drops(), "not at 1440");
        s.set_resolution(1080);
        assert!(s.offers_three_drops());
        assert_eq!(s.print_mode(), ML_720X1080, "2 by default");
        s.set_drop_sizes(true);
        assert_eq!(
            (s.print_mode(), s.job_weave().mode),
            (SML_720X1080, SML_720X1080)
        );
        assert_eq!(s.color_builtin(), ColorBuiltin::M1630ProSml1080);
        let f = s.project_file(None, crate::project::Embed::Never).unwrap();
        assert!(f.sheet.print.three_drops, "saved with the sheet");
        s.set_resolution(1440);
        assert_eq!(s.print_mode(), ML_720X1440, "ignored at 1440");
        assert!(!s.offers_three_drops());
        // The original: offered at 720 × 1080 and 3 by default (as
        // Wellprint), with its own built-in color at full ink; a choice of 2
        // sticks, and a file from before 1.12.8 (three_drops false, no
        // choice) gets the default.
        s.set_printer_model(PrinterModel::Original);
        s.set_resolution(1080);
        s.print.drop_sizes = None;
        s.print.three_drops = false;
        assert!(s.offers_three_drops(), "on the original too");
        assert_eq!(s.print_mode(), SML_720X1080, "3 by default");
        assert_eq!(
            (s.color_builtin(), s.builtin_scale()),
            (ColorBuiltin::M1630Original, 1.0)
        );
        s.set_drop_sizes(false);
        assert_eq!(s.print_mode(), ML_720X1080, "2 when chosen");
        s.set_printer_model(PrinterModel::Pro);
        s.set_resolution(1080);
        assert_eq!(s.print_mode(), ML_720X1080, "the Pro's default stays 2");
        s.print.drop_sizes = None;
        assert_eq!(s.print_mode(), ML_720X1080);
        s.set_printer_model(PrinterModel::Original);
        s.set_resolution(1440);
        assert!(!s.offers_three_drops(), "not at 1440");
        let mut plan = crate::print::Plan::example(10);
        plan.mode = SML_720X1080;
        assert!(s.job_log_line(&plan).contains("720 × 1080 dpi, 3 drops"));
    }

    /// The resolution: each printer's default (the Pro 1440, the original
    /// 1080), a choice kept per sheet, one the printer doesn't offer
    /// ignored; the weave, the built-in color and the job follow it.
    #[test]
    fn the_resolution_follows_the_printer_and_the_choice() {
        use opendtf_protocol::mode::{ML_720X1080, ML_720X1440};
        use opendtf_protocol::printers::ColorBuiltin;
        let mut s = State::new();
        s.set_printer_model(PrinterModel::Pro);
        assert_eq!(
            (s.print_mode(), s.job_weave().mode),
            (ML_720X1440, ML_720X1440)
        );
        assert_eq!(s.print_modes(), [ML_720X1440, ML_720X1080]);
        assert_eq!(s.print.resolution, None);
        s.set_resolution(1080);
        assert_eq!(
            (s.print_mode(), s.print.resolution),
            (ML_720X1080, Some(1080))
        );
        assert_eq!(s.job_weave().mode, ML_720X1080);
        assert_eq!(s.color_builtin(), ColorBuiltin::M1630Pro1080);
        s.set_resolution(1440);
        assert_eq!((s.print_mode(), s.print.resolution), (ML_720X1440, None));
        assert_eq!(s.color_builtin(), ColorBuiltin::M1630Pro);
        s.set_printer_model(PrinterModel::Original);
        // The original prints 720 × 1080 with three drop sizes by default.
        let sml = ML_720X1080.with_drops(3);
        assert_eq!(s.print_mode(), sml);
        assert_eq!(s.job_weave().mode, sml);
        // A saved value the printer doesn't offer is ignored.
        s.print.resolution = Some(2160);
        assert_eq!(s.print_mode(), sml);
    }

    #[test]
    fn each_model_uses_its_own_built_in_color() {
        use opendtf_protocol::printers::ColorBuiltin;
        use opendtf_rip::job::BuiltinColor;
        let mut s = State::new();
        s.items.push(crate::Item::new(
            "art",
            image::RgbaImage::from_pixel(8, 8, image::Rgba([200, 40, 30, 255])),
            10.0,
        ));
        s.set_printer_model(PrinterModel::Pro);
        assert_eq!(
            s.settings_for(&s.items[0]).builtin_color,
            BuiltinColor::M1630
        );
        assert_eq!(s.settings_for(&s.items[0]).builtin_scale, 1.0);
        assert_eq!(
            s.color.printer_name(s.color_builtin()),
            "Built-in M1630 Pro profile"
        );
        s.set_printer_model(PrinterModel::Original);
        assert_eq!(s.color_builtin(), ColorBuiltin::M1630Original);
        let set = s.settings_for(&s.items[0]);
        assert_eq!(set.builtin_color, BuiltinColor::M1630Original);
        assert_eq!(
            crate::render::job_options(&set, 720, 720).builtin_color,
            BuiltinColor::M1630Original
        );
        // Its model is made for 720 × 1080, its default mode: unscaled; at
        // 1440 it puts 0.75 of the ink per row.
        assert_eq!(set.builtin_scale, 1.0);
        s.set_resolution(1440);
        let set = s.settings_for(&s.items[0]);
        assert_eq!(set.builtin_scale, 0.75);
        assert_eq!(
            crate::render::job_options(&set, 720, 720).ink_volume,
            [0.75; 4]
        );
        s.set_resolution(1080);
        assert_eq!(
            s.color.printer_name(s.color_builtin()),
            "Built-in M1630 profile"
        );
        // Old preferences without a model load as the Pro: its built-in.
        let old: crate::prefs::Prefs = serde_json::from_str(r#"{"margin_mm": 105.0}"#).unwrap();
        assert_eq!(
            old.printer_model.unwrap().color_builtin(),
            ColorBuiltin::M1630Pro
        );
    }

    /// Board 45: the question's cards start with the M1630 Pro picked;
    /// Use… without another pick sets the Pro.
    #[test]
    fn the_question_picks_the_pro_by_default() {
        let mut s = State::new();
        s.prefs.prefs.printer_model = None;
        s.usb = Some(crate::device::SERIES_NAME.into());
        assert_eq!(s.model_pick_or_default(), Pick::Model(PrinterModel::Pro));
        s.model_confirm();
        assert_eq!(s.prefs.prefs.printer_model, Some(PrinterModel::Pro));
    }

    #[test]
    fn not_listed_sets_nothing() {
        let mut s = State::new();
        s.prefs.prefs.printer_model = None;
        s.usb = Some(crate::device::SERIES_NAME.into());
        s.model_choose(Pick::NotListed);
        s.model_confirm();
        assert_eq!(s.prefs.prefs.printer_model, None);
        assert!(!s.model_ask_open());
        assert!(s.refuse_printer_off());
    }

    /// A USB error from the Lancelot driver, from any printer action, reads
    /// as a plain sentence (the raw text goes to the support log only).
    #[test]
    fn the_lancelot_driver_error_is_explained() {
        let raw = "usb: incompatible driver is installed for this device";
        assert!(crate::print::driver_conflict(raw));
        assert!(crate::print::driver_conflict(
            "Head cleaning: USB: Incompatible driver is installed"
        ));
        assert!(crate::print::driver_conflict(
            "usb: operation not supported"
        ));
        assert!(!crate::print::driver_conflict("no device 1234:5678 found"));
        assert_eq!(crate::print::explain(raw), crate::print::DRIVER_CONFLICT);
        assert!(!crate::print::explain(raw).contains("usb:"));
        // Other errors are unchanged.
        assert!(crate::print::explain("no device 1234:5678 found").contains("Check the cable"));
    }

    /// Windows, printer on USB but held by the Lancelot driver (link In
    /// use): printing, maintenance, start-up and moves are refused with the
    /// fix, and their menu items are disabled; elsewhere nothing changes.
    #[test]
    fn printer_actions_wait_for_the_driver_switch() {
        let mut s = State::new();
        s.prefs.prefs.printer_model = Some(PrinterModel::Pro);
        s.link = crate::device::Link::InUse;
        assert_eq!(s.driver_blocked(), None, "not on Windows");
        crate::TEST_WINDOWS.with(|c| c.set(true));
        assert_eq!(s.driver_blocked(), Some(crate::DRIVER_BLOCKED));
        s.request_maint(crate::print::MaintOp::Clean);
        assert!(
            matches!(s.print_flow, crate::PrintFlow::Idle),
            "no confirmation opened"
        );
        assert_eq!(s.message.as_deref(), Some(crate::DRIVER_BLOCKED));
        s.message = None;
        s.request_nozzle_check();
        assert!(matches!(s.print_flow, crate::PrintFlow::Idle));
        assert_eq!(s.message.as_deref(), Some(crate::DRIVER_BLOCKED));
        s.request_start(None);
        assert!(
            s.device.lock().unwrap().request.is_none(),
            "no start-up asked"
        );
        s.message = None;
        s.manual(crate::print::ManualOp::HomeAndCap);
        assert_eq!(s.message.as_deref(), Some(crate::DRIVER_BLOCKED));
        let menu = crate::menus::items(&s, false);
        for id in [
            "printer-start",
            "printer-nozzle",
            "printer-clean",
            "printer-power-flush",
        ] {
            let m = menu
                .iter()
                .find(|m| m.item_id() == id)
                .unwrap_or_else(|| panic!("{id}"));
            assert!(!m.meta.enabled, "{id} disabled");
        }
        // Switched (the link leaves In use): allowed again.
        s.link = crate::device::Link::Absent;
        assert_eq!(s.driver_blocked(), None);
        crate::TEST_WINDOWS.with(|c| c.set(false));
    }

    /// One Drop sizes control (Output › Quality): Small only · 2 · 3, with
    /// 3 only where offered; older sheets keep what they printed with; the
    /// choice reaches the RIP as its drop mode.
    #[test]
    fn one_drop_sizes_control_migrates_and_maps_to_the_rip() {
        use crate::Drops;
        use opendtf_rip::job::CmykDrops;
        let cmyk = |s: &State| {
            let st = crate::render::Settings {
                three_drops: s.print_mode().drops == 3,
                large_drops: s.print.large_drops,
                ..Default::default()
            };
            crate::render::job_options(&st, 720, 1080).cmyk_drops
        };
        let mut s = State::new();
        // The Pro: 2 by default; 3 offered at 1080 only.
        s.set_printer_model(PrinterModel::Pro);
        assert_eq!(s.drops(), Drops::Two);
        assert!(!s.offers_three_drops(), "1440: Small only and 2");
        s.set_resolution(1080);
        assert!(s.offers_three_drops());
        for (d, want) in [
            (Drops::SmallOnly, CmykDrops::SmallOnly),
            (Drops::Two, CmykDrops::SmallLarge),
            (Drops::Three, CmykDrops::ThreeDrops),
        ] {
            s.set_drops(d);
            assert_eq!((s.drops(), cmyk(&s)), (d, want));
        }
        s.set_resolution(1440);
        assert_eq!(s.drops(), Drops::Two, "3 isn't offered at 1440: 2");
        // The original: 3 by default at 1080, 2 at 1440.
        s.set_printer_model(PrinterModel::Original);
        s.print = crate::Print::default();
        assert_eq!(s.drops(), Drops::Three);
        s.set_resolution(1440);
        assert_eq!(s.drops(), Drops::Two);
        // Older sheets: small drops only stays small only (even on the
        // original at 1080); a saved 3 stays 3; large drops gets the default.
        let old = |json: &str| -> crate::Print { serde_json::from_str(json).unwrap() };
        s.set_resolution(1080);
        s.print = crate::Print {
            resolution: Some(1080),
            ..old(r#"{"large_drops": false}"#)
        };
        assert_eq!(s.drops(), Drops::SmallOnly);
        s.print = crate::Print {
            resolution: Some(1080),
            ..old(r#"{"large_drops": true, "three_drops": true}"#)
        };
        assert_eq!(s.drops(), Drops::Three);
        s.set_printer_model(PrinterModel::Pro);
        s.print = crate::Print {
            resolution: Some(1080),
            ..old(r#"{"large_drops": true}"#)
        };
        assert_eq!(s.drops(), Drops::Two);
    }

    /// The Print dialog says the resolution once: Passes is just the count,
    /// Resolution carries the mode, passes per band and drops.
    #[test]
    fn the_print_dialog_names_the_resolution_once() {
        let scene = crate::scenes::SCENES
            .iter()
            .find(|(n, _)| *n == "print-confirm")
            .unwrap()
            .1;
        let mut s = State::new();
        scene(&mut s);
        let mut rt = rune::Runtime::new(
            s,
            crate::view::view,
            (1440.0, 900.0),
            rune::Env::new(true, 1.0),
        );
        rt.frame(1.0 / 60.0);
        let texts: Vec<String> = rt
            .elements()
            .into_iter()
            .filter_map(|e| e.text.clone())
            .collect();
        assert!(
            texts
                .iter()
                .any(|t| t.ends_with(" passes") && t.chars().next().unwrap().is_ascii_digit()),
            "{texts:?}"
        );
        assert!(!texts.iter().any(|t| t.contains("pass weave")), "{texts:?}");
        assert_eq!(
            texts.iter().filter(|t| t.contains("720 × 1440")).count(),
            1,
            "{texts:?}"
        );
    }
}
