//! Settings › Calibration › Carriage travel › Measure…: confirm, the walk
//! (`print::ManualOp::MeasureTravel`, Stop between steps), then the result,
//! saved to printer.toml only when the user says so.

use opendtf_protocol::profile::PrinterProfile;
use opendtf_usb::travel::TravelOutcome;

use crate::State;
use crate::print::ManualOp;

#[derive(Debug, Clone, PartialEq)]
pub enum TravelUi {
    /// What will happen; Start needs "I'm at the printer".
    Confirm { at_printer: bool },
    /// The walk is running (Stop asked: `stopping`).
    Running { stopping: bool },
    /// Done: the result to save or discard.
    Done(TravelOutcome),
    /// It couldn't run or finish.
    Failed(String),
}

impl State {
    /// Measure…: ask first.
    pub fn travel_ask(&mut self) {
        if let Err(e) = self.manual_ready() {
            self.message = Some(format!("Carriage travel: {e}"));
            return;
        }
        self.travel_ui = Some(TravelUi::Confirm { at_printer: false });
    }

    pub fn travel_toggle_at_printer(&mut self) {
        if let Some(TravelUi::Confirm { at_printer }) = &mut self.travel_ui {
            *at_printer = !*at_printer;
        }
    }

    /// Start: the walk on the print worker.
    pub fn travel_start(&mut self) {
        if !matches!(self.travel_ui, Some(TravelUi::Confirm { at_printer: true })) {
            return;
        }
        let _ = crate::print::take_travel_result();
        if let Err(e) = self.manual_ready() {
            self.travel_ui = Some(TravelUi::Failed(e.into()));
            return;
        }
        crate::support::info("carriage travel: measuring");
        self.manual(ManualOp::MeasureTravel);
        self.travel_ui = Some(
            if self.print_flow.manual() == Some(ManualOp::MeasureTravel) {
                TravelUi::Running { stopping: false }
            } else {
                TravelUi::Failed(
                    self.message
                        .clone()
                        .unwrap_or_else(|| "The measurement couldn't start.".into()),
                )
            },
        );
    }

    /// Stop: before the next step; then home and capped, nothing saved.
    pub fn travel_stop(&mut self) {
        if let crate::PrintFlow::Manual {
            op: ManualOp::MeasureTravel,
            progress,
        } = &self.print_flow
        {
            progress.control.cancel();
        }
        if let Some(TravelUi::Running { stopping }) = &mut self.travel_ui {
            *stopping = true;
        }
    }

    /// The walk ended: show its outcome. True when the screen changes.
    pub fn tick_travel(&mut self) -> bool {
        if !matches!(self.travel_ui, Some(TravelUi::Running { .. }))
            || self.print_flow.manual() == Some(ManualOp::MeasureTravel)
        {
            return false;
        }
        let stopped = matches!(self.travel_ui, Some(TravelUi::Running { stopping: true }));
        self.travel_ui = Some(match crate::print::take_travel_result() {
            Some(out) if stopped => TravelUi::Failed(format!(
                "Stopped. {}",
                match &out.returned {
                    Ok(()) => "The carriage is home and capped; nothing was saved.".to_string(),
                    Err(e) => format!(
                        "The carriage couldn't go home ({e}): switch the printer off, slide the \
                         carriage back home by hand, then switch it on."
                    ),
                }
            )),
            Some(out) => {
                // Plain words, no quotes: the support bundle keeps them
                // (its name filter blanks anything quoted).
                crate::support::info(format!(
                    "carriage travel: last clear {}; {}",
                    out.last_clear
                        .map_or_else(|| "none".to_string(), |c| c.to_string()),
                    out.stopped.as_deref().map_or_else(
                        || "walked to the end of the range".to_string(),
                        |s| { format!("stopped: {s}") }
                    )
                ));
                match out.last_clear {
                    Some(_) => TravelUi::Done(out),
                    // Not one step cleared: nothing measured.
                    None => TravelUi::Failed(format!(
                        "Measuring didn't finish: {}. Nothing was saved. {}",
                        out.stopped
                            .as_deref()
                            .unwrap_or("the carriage didn't clear the first step"),
                        match &out.returned {
                            Ok(()) => "The carriage is home and capped.".to_string(),
                            Err(e) => format!(
                                "The carriage couldn't go home ({e}): switch the printer off, \
                                 slide the carriage back home by hand, then switch it on."
                            ),
                        }
                    )),
                }
            }
            None => TravelUi::Failed(
                self.message
                    .clone()
                    .unwrap_or_else(|| "The measurement didn't finish.".into()),
            ),
        });
        true
    }

    /// Save the measured travel to printer.toml.
    pub fn travel_save(&mut self) {
        let Some(TravelUi::Done(out)) = &self.travel_ui else {
            return;
        };
        let Some(m) = out.max_travel else {
            self.travel_ui = None;
            return;
        };
        // This printer's (its feed calibration and other printers' values
        // are kept).
        let saved = PrinterProfile::update(|p| p.max_travel = m).map(|_| ());
        self.travel_ui = None;
        // The printable width follows the travel.
        self.refresh_roll();
        self.message = Some(match saved {
            Ok(()) => {
                crate::support::info(format!("carriage travel: saved {m}"));
                format!(
                    "Carriage travel saved: {} counts.",
                    crate::view_prefs::fmt_thousands(m)
                )
            }
            Err(e) => format!("Couldn't save the carriage travel: {e}"),
        });
    }

    pub fn travel_close(&mut self) {
        if !matches!(self.travel_ui, Some(TravelUi::Running { .. })) {
            self.travel_ui = None;
        }
    }
}

impl State {
    /// Settings › Printers › Calibration › Film edge to print start: tenths
    /// of a mm on the printer profile's, saved in printer.toml for the
    /// chosen printer. The canvas's guard strip and printable width follow.
    pub fn set_film_edge_adjust(&mut self, tenths: i32) {
        let m = opendtf_protocol::profile::FILM_EDGE_ADJUST_MAX;
        let v = tenths.clamp(-m, m);
        match PrinterProfile::update(|p| p.film_edge_adjust = v) {
            Ok(_) => {
                crate::support::info(format!(
                    "film edge to print start: {:+.1} mm",
                    v as f64 / 10.0
                ));
                self.refresh_roll();
                self.sheet_changed();
            }
            Err(e) => self.message = Some(format!("Couldn't save the film edge: {e}")),
        }
    }

    /// Settings › Printers › Calibration › Far-side film guard: tenths of a
    /// mm on the printer profile's, saved in printer.toml for the chosen
    /// printer (0 mm without a far guard).
    pub fn set_far_guard_adjust(&mut self, tenths: i32) {
        let m = opendtf_protocol::profile::FAR_GUARD_ADJUST_MAX;
        let v = tenths.clamp(-m, m);
        // Tests never write the real printer.toml.
        #[cfg(test)]
        let saved: Result<(), String> = {
            crate::TEST_FAR_ADJUST.with(|c| c.set(v));
            Ok(())
        };
        #[cfg(not(test))]
        let saved = PrinterProfile::update(|p| p.far_guard_adjust = v).map(|_| ());
        match saved {
            Ok(_) => {
                crate::support::info(format!("far-side film guard: {:+.1} mm", v as f64 / 10.0));
                self.refresh_roll();
                self.sheet_changed();
            }
            Err(e) => self.message = Some(format!("Couldn't save the far guard: {e}")),
        }
    }

    /// Settings › Calibration › Feed calibration: hundredths of a percent on
    /// the printer profile's feed scale (clamped to ±1 %), saved in
    /// printer.toml for the chosen printer, with its carriage travel. Prints
    /// from now on use it.
    pub fn set_feed_adjust(&mut self, hundredths: i32) {
        let m = opendtf_protocol::weave::FEED_ADJUST_MAX;
        let v = hundredths.clamp(-m, m);
        let saved = PrinterProfile::update(|p| p.feed_adjust = v).map(|_| ());
        match saved {
            Ok(()) => {
                crate::support::info(format!("feed calibration: {:+.2} %", v as f64 / 100.0));
                self.sheet_changed();
            }
            Err(e) => self.message = Some(format!("Couldn't save the feed calibration: {e}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opendtf_usb::travel::TravelIo;

    /// The outcome slot is one per process: these tests take turns.
    static SLOT: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// A carriage that simply can't go past `end` (the original M1630:
    /// Ben's stopped at 12 020 / 12 040 with no end-sensor reading).
    struct Short {
        pos: i32,
        end: i32,
        moves: Vec<i32>,
        homed: bool,
    }

    impl TravelIo for Short {
        fn position(&mut self) -> Result<i32, String> {
            Ok(self.pos)
        }
        fn status(&mut self) -> Result<u8, String> {
            Ok(if self.pos <= 15 { 0x13 } else { 0x19 })
        }
        fn move_to(&mut self, to: i32) -> Result<i32, String> {
            self.moves.push(to);
            self.pos = (to + 3).min(self.end);
            Ok(self.pos)
        }
        fn home_and_cap(&mut self, _log: &mut dyn FnMut(&str)) -> Result<(), String> {
            self.pos = 2;
            self.homed = true;
            Ok(())
        }
    }

    #[test]
    fn a_short_carriage_is_measured_from_inside_its_travel() {
        let _turn = SLOT.lock().unwrap_or_else(|e| e.into_inner());
        let mut c = Short {
            pos: 4,
            end: 12_030,
            moves: Vec::new(),
            homed: false,
        };
        crate::print::measure_travel(&mut c, &mut |_| {}).unwrap();
        let out = crate::print::take_travel_result().expect("an outcome");
        // The approach to 10 000 comes in hops of at most 2 000 counts, each
        // planned from where the carriage is; never the Pro's 13 000.
        let approach: Vec<i32> = c
            .moves
            .iter()
            .copied()
            .take_while(|m| *m <= crate::print::TRAVEL_MEASURE_FROM)
            .collect();
        assert_eq!(approach.last(), Some(&crate::print::TRAVEL_MEASURE_FROM));
        let mut at = 4;
        for m in &approach {
            assert!(m - at <= opendtf_usb::travel::APPROACH_HOP, "{at} -> {m}");
            at = *m;
        }
        assert!(
            c.moves.iter().all(|m| *m <= 12_070),
            "stops at the first missed step"
        );
        assert_eq!(out.last_clear, Some(12_030));
        assert_eq!(out.max_travel, Some(12_000));
        assert!(out.stopped.unwrap().contains("12030"));
        assert!(c.homed);
    }

    #[test]
    fn a_pro_with_its_end_sensor_measures_near_13_800() {
        let _turn = SLOT.lock().unwrap_or_else(|e| e.into_inner());
        let mut c = opendtf_usb::travel::sim::SimCarriage::at_home(Some(13_800));
        let r = crate::print::measure_travel(&mut c, &mut |_| {});
        let out = crate::print::take_travel_result().expect("an outcome");
        assert!(
            r.is_err(),
            "the latched board can't go home: told to power-cycle"
        );
        assert_eq!(out.last_clear, Some(13_780));
        assert_eq!(out.max_travel, Some(13_750));
    }

    #[test]
    fn start_needs_at_the_printer_and_a_ready_printer() {
        let mut s = State::new();
        s.prefs.prefs.printer_tools = true;
        s.travel_ask();
        assert_eq!(s.travel_ui, None, "no printer: not even asked");
        s.travel_ui = Some(TravelUi::Confirm { at_printer: false });
        s.travel_start();
        assert_eq!(s.travel_ui, Some(TravelUi::Confirm { at_printer: false }));
        s.travel_toggle_at_printer();
        s.travel_start();
        assert!(
            matches!(s.travel_ui, Some(TravelUi::Failed(_))),
            "no printer: it says so instead of moving"
        );
        s.travel_close();
        assert_eq!(s.travel_ui, None);
    }

    #[test]
    fn the_result_shows_when_the_walk_ends_and_running_cant_be_closed() {
        let _turn = SLOT.lock().unwrap_or_else(|e| e.into_inner());
        let mut s = State::new();
        s.travel_ui = Some(TravelUi::Running { stopping: false });
        s.travel_close();
        assert!(
            s.travel_ui.is_some(),
            "the walk can't be dismissed, only stopped"
        );
        let mut c = Short {
            pos: 4,
            end: 12_030,
            moves: Vec::new(),
            homed: false,
        };
        crate::print::measure_travel(&mut c, &mut |_| {}).unwrap();
        assert!(s.tick_travel());
        assert!(matches!(s.travel_ui, Some(TravelUi::Done(ref o)) if o.max_travel == Some(12_000)));
    }

    #[test]
    fn a_walk_that_clears_nothing_says_measuring_didnt_finish_with_the_reason() {
        let _turn = SLOT.lock().unwrap_or_else(|e| e.into_inner());
        let mut s = State::new();
        s.travel_ui = Some(TravelUi::Running { stopping: false });
        // Settling that never ends (the original M1630, before 1.8.4's wait
        // would have been one): nothing is cleared.
        let mut c = opendtf_usb::travel::sim::SimCarriage::at_home(None);
        c.settle_reads = 10_000;
        let _ = crate::print::measure_travel(&mut c, &mut |_| {});
        assert!(s.tick_travel());
        match &s.travel_ui {
            Some(TravelUi::Failed(m)) => {
                assert!(m.starts_with("Measuring didn't finish"), "{m}");
                assert!(m.contains("didn't settle"), "{m}");
                assert!(m.contains("Nothing was saved"), "{m}");
            }
            other => panic!("{other:?}"),
        }
    }
}
