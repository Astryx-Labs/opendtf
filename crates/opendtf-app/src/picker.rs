//! The toolbar's printer picker (board 42): every printer the sheet can
//! print on, grouped as in Settings › Printers, each with its name, short
//! name, state and ink; the chosen one; which one is printing.
//!
//! The chosen printer is the sheet's (`State::sheet_printer`: `None` for the
//! M1630, `escp:<id>` for a printer on OpenDTF's driver, a queue name for a
//! printer on this computer). Choosing one never moves or starts anything,
//! and is refused while a job prints.

use crate::State;
use crate::escp_ui::{EscpState, Ink, SHEET_PREFIX};

/// Where a printer is listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    /// The M1630 ("DTF").
    Dtf,
    /// On OpenDTF's own driver.
    Driver,
    /// On this computer (its own driver).
    Computer,
}

impl Group {
    pub fn title(self) -> &'static str {
        match self {
            Group::Dtf => "DTF",
            Group::Driver => "OpenDTF driver",
            Group::Computer => "On this computer",
        }
    }
}

/// How a state reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Good,
    Busy,
    Warn,
    Bad,
    Quiet,
}

impl Tone {
    pub fn rgb(self) -> u32 {
        match self {
            Tone::Good => 0x4cc38a,
            Tone::Busy => 0x4c8dff,
            Tone::Warn => 0xe5b94e,
            Tone::Bad => 0xf06b6b,
            Tone::Quiet => 0x6b7280,
        }
    }
}

/// One printer in the picker.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// Its `sheet_printer` value.
    pub key: Option<String>,
    pub group: Group,
    pub name: String,
    /// For narrow windows ("ET-2800", "M1630", "G3070").
    pub short: String,
    /// "USB", "Wi-Fi · 192.168.1.72", "Letter · 300 dpi".
    pub line: String,
    /// "Ready", "Out of paper", …
    pub state: String,
    pub tone: Tone,
    /// C M Y K, when the printer reports them.
    pub inks: Vec<Ink>,
}

/// The model part of a printer's name: the brand (first word) and a
/// trailing "series" left out ("EPSON ET-2800 Series" → "ET-2800",
/// "Brother HL-L2350DW series" → "HL-L2350DW"), so two printers of one
/// brand don't both read "EPSON".
pub fn model_part(name: &str) -> String {
    let words: Vec<&str> = name
        .split_whitespace()
        .filter(|w| !w.eq_ignore_ascii_case("series"))
        .collect();
    match words.as_slice() {
        [] => name.trim().to_string(),
        [one] => one.to_string(),
        [_, model, ..] => model.to_string(),
    }
}

/// An Epson state's word and tone.
fn escp_look(st: &EscpState) -> Tone {
    match st {
        EscpState::Ready | EscpState::Online | EscpState::Connected => Tone::Good,
        EscpState::Printing => Tone::Busy,
        EscpState::InkLow | EscpState::OutOfPaper | EscpState::Offline | EscpState::NotFound => {
            Tone::Warn
        }
        EscpState::InkEmpty | EscpState::Jammed | EscpState::CoverOpen | EscpState::Stopped => {
            Tone::Bad
        }
        EscpState::Unknown => Tone::Quiet,
    }
}

impl State {
    /// A printer on this computer that OpenDTF also drives itself (the same
    /// model added on OpenDTF's driver): left out of the picker and the
    /// Print dialog's list (still in Settings › Printers).
    pub fn sys_driven_by_opendtf(&self, p: &crate::sysprint::SysPrinter) -> bool {
        self.escp_printers().iter().any(|e| {
            e.profile().is_some_and(|q| {
                opendtf_protocol::netfind::same_model(p.display_name(), &q.network_name)
            })
        })
    }

    fn m1630_entry(&self) -> Entry {
        let (dot, status) = crate::view::link_chip(self);
        let name = self.printer_name();
        // "M1630 Pro ready" → "Ready"; other states keep their words.
        let state = status
            .strip_prefix(&format!("{name} · "))
            .map(str::to_string)
            .unwrap_or_else(|| match status.strip_prefix(&format!("{name} ")) {
                Some(rest) => {
                    let mut c = rest.chars();
                    c.next()
                        .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                        .unwrap_or_default()
                }
                None if status == "Printer not connected" => "Not connected".into(),
                None => status.clone(),
            });
        let tone = match dot {
            0x4cc38a => Tone::Good,
            0x4c8dff => Tone::Busy,
            0x6b7280 | 0x9aa1ad => Tone::Quiet,
            0xe05a5a => Tone::Bad,
            _ => Tone::Warn,
        };
        Entry {
            key: None,
            group: Group::Dtf,
            short: name
                .split_whitespace()
                .next()
                .unwrap_or("M1630")
                .to_string(),
            name,
            line: "USB".into(),
            state,
            tone,
            inks: Vec::new(),
        }
    }

    fn escp_entry(&self, p: &crate::escp_ui::EscpPrinter) -> Entry {
        let st = self.escp_status(&p.id);
        let short = p
            .profile()
            .map(|q| q.file.printer.short_name.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| model_part(&p.name));
        Entry {
            key: Some(format!("{SHEET_PREFIX}{}", p.id)),
            group: Group::Driver,
            name: p.name.clone(),
            short,
            line: p.connection_label(),
            state: st.state.label().to_string(),
            tone: escp_look(&st.state),
            inks: st.inks,
        }
    }

    fn sys_entry(&self, p: &crate::sysprint::SysPrinter) -> Entry {
        let (word, _) = crate::view_prefs::sys_state_look(self.sys_state(&p.name));
        use opendtf_rip::sysprint::os::PrinterState as P;
        let tone = match self.sys_state(&p.name) {
            P::Ready => Tone::Good,
            P::Printing => Tone::Busy,
            P::NoPaper => Tone::Warn,
            P::Attention => Tone::Bad,
            P::Off | P::Unknown => Tone::Quiet,
        };
        Entry {
            key: Some(p.name.clone()),
            group: Group::Computer,
            name: p.display_name().to_string(),
            short: model_part(p.display_name()),
            line: crate::view_prefs::sys_summary(p),
            state: word.to_string(),
            tone,
            inks: Vec::new(),
        }
    }

    /// Every printer for the picker and the Print dialog: the M1630 (with
    /// the printer tools on), the printers on OpenDTF's driver, then the
    /// computer's printers OpenDTF doesn't drive itself.
    pub fn printer_entries(&self) -> Vec<Entry> {
        let mut out = Vec::new();
        if self.printer_tools() {
            out.push(self.m1630_entry());
        }
        for p in self.escp_printers() {
            out.push(self.escp_entry(p));
        }
        for p in self.sys_printers() {
            if !self.sys_driven_by_opendtf(p) || self.sheet_printer.as_deref() == Some(&p.name) {
                out.push(self.sys_entry(p));
            }
        }
        out
    }

    /// The chosen printer's entry (the sheet's), with its live state; while
    /// a job prints, the job's printer and progress.
    pub fn chosen_entry(&self) -> Entry {
        let key = self.sheet_printer.clone();
        let mut e = self
            .printer_entries()
            .into_iter()
            .find(|e| e.key == key)
            .unwrap_or_else(|| self.m1630_entry());
        if let Some((_, pct)) = self.printing_progress().filter(|(k, _)| *k == e.key) {
            e.tone = Tone::Busy;
            e.state = match (e.group, pct) {
                (Group::Computer, _) => "Sending to the printer…".into(),
                (_, Some(p)) => format!("Printing {:.0} %", p * 100.0),
                (_, None) => "Printing".into(),
            };
            if self.escp_stopping() {
                e.state = "Stopping…".into();
            }
        }
        e
    }

    /// Which printer a job is printing on now, and its share done (None
    /// when it isn't known): the M1630's passes, an Epson's bytes sent, a
    /// computer printer's send.
    pub fn printing_progress(&self) -> Option<(Option<String>, Option<f32>)> {
        if let Some(p) = self.print_flow.printing() {
            return Some((None, Some(p.done as f32 / p.total.max(1) as f32)));
        }
        if self.print_flow.phase().is_some() {
            return Some((None, None));
        }
        if let Some((id, f)) = self.escp_progress() {
            return Some((Some(format!("{SHEET_PREFIX}{id}")), Some(f)));
        }
        if self.sys.sending {
            return Some((self.sheet_printer.clone(), None));
        }
        None
    }

    /// A job is printing: the toolbar can't switch printers.
    pub fn printer_switch_blocked(&self) -> bool {
        self.printing_progress().is_some()
    }

    /// Choose the toolbar's printer (the sheet's). Refused while a job
    /// prints; nothing moves or starts.
    pub fn choose_printer(&mut self, key: Option<String>) {
        self.jog_open = false;
        if key == self.sheet_printer {
            return;
        }
        if self.printer_switch_blocked() {
            self.message = Some(
                "A job is printing: choose another printer when it's done (or stopped).".into(),
            );
            return;
        }
        self.sheet_printer = key;
        self.refresh_roll();
        self.sync_paper_media();
        self.escp_refresh_status();
    }

    /// The printers "Print on another printer ›" lists (all but the chosen).
    pub fn other_printers(&self) -> Vec<Entry> {
        self.printer_entries()
            .into_iter()
            .filter(|e| e.key != self.sheet_printer)
            .collect()
    }

    /// "Print on another printer ›": that printer's Print dialog for this
    /// sheet, once; the chosen printer stays.
    pub fn print_once_on(&mut self, key: Option<String>) {
        self.jobs.ui.add_menu = false;
        self.jog_open = false;
        if self.printer_switch_blocked() {
            self.message = Some("A job is printing: print there when it's done.".into());
            return;
        }
        if key == self.sheet_printer {
            self.request_print();
            return;
        }
        self.one_off_from = Some(self.sheet_printer.clone());
        self.sheet_printer = key;
        self.refresh_roll();
        self.request_print();
    }

    /// The one-off print's dialog closed (printed or not): back to the
    /// chosen printer.
    pub fn end_one_off(&mut self) {
        if let Some(k) = self.one_off_from.take() {
            self.sheet_printer = k;
            self.refresh_roll();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::escp_ui::{EscpPrinter, EscpStatus, WifiConn};
    use image::{Rgba, RgbaImage};
    use std::collections::HashMap;

    #[test]
    fn short_names_are_the_model_part() {
        assert_eq!(model_part("EPSON ET-2800 Series"), "ET-2800");
        assert_eq!(model_part("EPSON ET-8550 Series"), "ET-8550");
        assert_eq!(model_part("Canon G3070 series"), "G3070");
        assert_eq!(model_part("Brother HL-L2350DW series"), "HL-L2350DW");
        assert_eq!(model_part("Office"), "Office");
    }

    const EPSON: &str = "escp:epson-et2800-1";

    /// The M1630, an ET-2803 on OpenDTF's driver (Wi-Fi, Ready, inks) and
    /// the computer's printers (its Epson queue among them), one design.
    fn three() -> State {
        let mut s = State::default();
        s.sys.fake = Some(crate::sysprint::fake_printers());
        s.prefs.prefs.sys_printers = vec![
            crate::sysprint::SysPrinter::new("EPSON_ET_2800_Series"),
            crate::sysprint::SysPrinter::new("Canon_G3070_series"),
        ];
        s.install_sys_listed(Ok(crate::sysprint::fake_printers()));
        s.prefs.prefs.escp_printers = vec![EscpPrinter {
            id: "epson-et2800-1".into(),
            profile: "epson-et2800".into(),
            name: "EPSON ET-2800 Series".into(),
            wifi: Some(WifiConn {
                ip: "192.168.1.72".into(),
                found_as: "EPSON ET-2800 Series".into(),
                typed: false,
            }),
            ..Default::default()
        }];
        s.escp.fake_status = Some(HashMap::from([(
            "epson-et2800-1".to_string(),
            EscpStatus {
                state: EscpState::Ready,
                inks: ['C', 'M', 'Y', 'K']
                    .into_iter()
                    .map(|color| Ink {
                        color,
                        pct: 60,
                        low: false,
                    })
                    .collect(),
            },
        )]));
        let img = RgbaImage::from_pixel(300, 200, Rgba([30, 120, 220, 255]));
        let mut it = crate::Item::new("a.png", img, 60.0);
        it.x_mm = 30.0;
        it.y_mm = 30.0;
        s.items.push(it);
        crate::scenes::render_all_now(&mut s);
        s
    }

    /// Every printer, grouped; the computer's copy of the Epson OpenDTF
    /// drives is left out (Option A), in the picker and the Print dialog.
    #[test]
    fn the_picker_lists_every_printer_once() {
        let s = three();
        let e = s.printer_entries();
        let names: Vec<(Group, &str)> = e.iter().map(|e| (e.group, e.name.as_str())).collect();
        assert_eq!(
            names,
            vec![
                (Group::Dtf, "M1630 Pro"),
                (Group::Driver, "EPSON ET-2800 Series"),
                (Group::Computer, "Canon G3070 series"),
            ]
        );
        assert_eq!(e[1].short, "ET-2800");
        assert_eq!(e[2].short, "G3070");
        assert_eq!(e[1].inks.len(), 4);
        assert_eq!(e[2].state, "No paper");
        assert_eq!(crate::view::printer_choices(&s).len(), 3);
        // Still in Settings › Printers.
        assert_eq!(s.sys_printers().len(), 2);
    }

    /// Choosing a printer moves nothing and opens nothing; on the Epson the
    /// sheet is its paper. While a job prints there, switching is refused.
    #[test]
    fn choosing_a_printer_moves_nothing_and_is_blocked_while_printing() {
        let mut s = three();
        s.choose_printer(Some(EPSON.into()));
        assert_eq!(s.sheet_printer.as_deref(), Some(EPSON));
        assert!(s.escp.dialog.is_none() && s.sys.dialog.is_none() && !s.print_flow.dialog_open());
        assert_eq!((s.items[0].x_mm, s.items[0].y_mm), (30.0, 30.0));
        assert_eq!(s.media.sheet_size(), [215.9, 279.4]);
        assert_eq!(s.chosen_entry().name, "EPSON ET-2800 Series");
        // A send under way: the picker shows it, switching is refused.
        s.escp.hold_sends = true;
        s.request_print();
        s.confirm_escp_print();
        assert!(s.printer_switch_blocked());
        assert!(s.chosen_entry().state.starts_with("Printing"));
        s.choose_printer(None);
        assert_eq!(s.sheet_printer.as_deref(), Some(EPSON), "blocked");
        // Stop: the page ends and ejects; then switching works.
        s.escp_stop();
        assert_eq!(s.chosen_entry().state, "Stopping…");
        s.escp_finish_held();
        assert!(
            s.message.as_deref().unwrap_or("").contains("ejects"),
            "{:?}",
            s.message
        );
        assert!(!s.printer_switch_blocked());
        s.choose_printer(None);
        assert_eq!(s.sheet_printer, None);
        assert_eq!(s.media, crate::media::Media::default(), "the roll back");
    }

    /// Queued jobs remember their printer: an Epson job sends to the Epson
    /// (a dry run), a Canon job goes to the computer's printing, and the
    /// M1630 isn't needed for either.
    #[test]
    fn queued_jobs_print_on_their_own_printer() {
        let mut s = three();
        s.choose_printer(Some(EPSON.into()));
        s.add_to_queue();
        s.choose_printer(Some("Canon_G3070_series".into()));
        s.add_to_queue();
        let printers: Vec<Option<String>> =
            s.jobs.jobs.iter().map(|j| j.info.printer.clone()).collect();
        assert_eq!(
            printers,
            vec![Some(EPSON.into()), Some("Canon_G3070_series".into())]
        );
        assert_eq!(s.jobs.jobs[0].info.est.film_mm, 0.0, "no film on paper");
        s.queue_toggle();
        for _ in 0..4 {
            s.pump_queue();
        }
        assert!(s.jobs.jobs.is_empty(), "both printed");
        assert_eq!(s.jobs.history.len(), 2);
        assert!(s.jobs.history.iter().all(|h| h.outcome.ok()));
        assert!(
            s.escp
                .last_dry_run
                .clone()
                .unwrap()
                .unwrap()
                .contains("192.168.1.72:9100")
        );
        assert!(s.sys.last_dry_run.is_some());
    }

    /// Stopping a queued Epson job stops the queue (as on the M1630).
    #[test]
    fn stopping_a_queued_epson_job_stops_the_queue() {
        let mut s = three();
        s.choose_printer(Some(EPSON.into()));
        s.add_to_queue();
        s.add_to_queue();
        s.escp.hold_sends = true;
        s.queue_toggle();
        s.pump_queue();
        assert!(s.escp.active.is_some());
        s.escp_stop();
        s.escp_finish_held();
        assert!(s.jobs.stop.is_some(), "the queue stopped");
        assert_eq!(s.jobs.history.len(), 1);
        assert!(!s.jobs.history[0].outcome.ok());
        s.pump_queue();
        assert!(s.escp.active.is_none(), "nothing else started");
    }

    /// "Print on another printer ›": that printer's dialog once; the
    /// chosen printer and the sheet's media stay.
    #[test]
    fn print_on_another_printer_is_a_one_off() {
        let mut s = three();
        let media = s.media;
        s.print_once_on(Some(EPSON.into()));
        assert!(s.escp.dialog.is_some());
        assert_eq!(s.media, media, "a one-off keeps the sheet's media");
        s.close_escp_print();
        s.poll_jobs();
        assert_eq!(s.sheet_printer, None, "back on the M1630");
        assert_eq!(s.media, media);
    }

    fn app(s: State, w: f32) -> rune::Runtime<State> {
        let mut rt =
            rune::Runtime::new(s, crate::view::view, (w, 900.0), rune::Env::new(true, 1.0));
        rt.invalidate();
        for _ in 0..20 {
            rt.frame(1.0 / 60.0);
        }
        rt
    }

    fn rect(rt: &rune::Runtime<State>, key: &str) -> [f32; 4] {
        rt.elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("no {key}"))
            .rect
    }

    fn texts(rt: &rune::Runtime<State>) -> String {
        rt.elements()
            .into_iter()
            .filter_map(|e| e.text.clone())
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The printer group keeps one width (the M1630's with its moves), so
    /// Preflight and Print sheet don't move; narrow, the short name.
    #[test]
    fn the_toolbar_layout_does_not_jump() {
        let s = three();
        let rt = app(s, 1440.0);
        let (g, p) = (rect(&rt, "printer-group"), rect(&rt, "print"));
        assert!(texts(&rt).contains("M1630 Pro"));
        let mut s = rt.state;
        s.choose_printer(Some(EPSON.into()));
        let rt = app(s, 1440.0);
        let (g2, p2) = (rect(&rt, "printer-group"), rect(&rt, "print"));
        assert_eq!((g[2], p[0], p[2]), (g2[2], p2[0], p2[2]));
        assert!(texts(&rt).contains("EPSON ET-2800 Series"));
        let mut s = rt.state;
        s.jog_open = true;
        let rt = app(s, 1440.0);
        let t = texts(&rt);
        for w in [
            "DTF",
            "OPENDTF DRIVER",
            "ON THIS COMPUTER",
            "Print a test page",
            "Details…",
            "Add a printer…",
            "Printer settings…",
        ] {
            assert!(t.contains(w), "{w}: {t}");
        }
        let mut s = rt.state;
        s.jog_open = false;
        let rt = app(s, 1000.0);
        let t = texts(&rt);
        assert!(
            t.contains("ET-2800") && !t.contains("EPSON ET-2800 Series"),
            "{t}"
        );
    }
}
