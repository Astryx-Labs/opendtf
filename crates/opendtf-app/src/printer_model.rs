//! Which printer this is: the M1630 Pro or the original M1630 (beta). Both
//! look the same over USB, so the user says ("Which printer is this?" when
//! one first connects, or Settings › Printer › Connection). The model sets
//! the pump, the cutter and the print motion
//! ([`opendtf_protocol::model::PrinterModel`]).

use opendtf_protocol::model::PrinterModel;

use crate::State;

/// What the model question offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    Model(PrinterModel),
    /// "My printer isn't listed": nothing is set, nothing moves.
    NotListed,
}

impl State {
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

    /// "Use …" in the question.
    pub fn model_confirm(&mut self) {
        match self.model_pick.take() {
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
             Printer › Connection)."
                .into(),
        );
    }

    /// Change the printer model (Settings › Connection, or the question).
    /// Refused while the printer works. Switching also moves the print
    /// start to the new model's default if it was at the old one's, and
    /// turns the cutter off on a model without one.
    pub fn set_printer_model(&mut self, m: PrinterModel) {
        let old = self.prefs.prefs.printer_model;
        if old == Some(m) {
            return;
        }
        if !self.idle() {
            self.message = Some("The printer is busy. Change the model when it's idle.".into());
            return;
        }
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
        crate::support::info(format!("printer model: {}", m.key()));
        self.message = Some(if m.beta() {
            format!(
                "Printer model: {}. Support for it is in beta: measure the carriage travel \
                 (Settings › Calibration › Measure…) before printing wide.",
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
}
