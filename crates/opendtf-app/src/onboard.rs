//! First-run onboarding (board 44), in place of the old welcome dialog: a
//! short setup in one sheet. Welcome · Printers (USB and the network looked
//! at once, matched to printer profiles) · Connect (only what needs doing)
//! · Media & ink · First check (each check only on a click) · Done (a
//! three-point tour). Every step can be skipped; every setting it makes is
//! also in Settings.
//!
//! Fresh installs only (no preferences yet); people who update never see
//! it. Help › Set up OpenDTF again… reruns it with today's printers
//! checked, and Help › Quick tour shows the tour alone. Nothing prints or
//! moves without a click: finding printers only lists USB devices and asks
//! on this computer's network.

use std::collections::HashSet;

use opendtf_protocol::model::PrinterModel;

use crate::State;
use crate::escp_ui::{Pick, WifiConn, profile, profile_for_model, profiles};

/// The steps, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Welcome,
    Printers,
    /// Printers › Search printer models… (a sub-page of Printers).
    Search,
    Connect,
    Media,
    Check,
    Done,
}

impl Step {
    /// The step bar's name.
    pub fn name(self) -> &'static str {
        match self {
            Step::Welcome => "Welcome",
            Step::Printers | Step::Search => "Printers",
            Step::Connect => "Connect",
            Step::Media => "Media & ink",
            Step::Check => "First check",
            Step::Done => "Done",
        }
    }
}

/// How a searched printer is connected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Conn {
    Wifi,
    Usb,
    NotYet,
}

/// What one row of the Printers step is.
#[derive(Debug, Clone, PartialEq)]
pub enum RowKind {
    /// The M1630 on USB (its model from the menu).
    M1630,
    /// A printer OpenDTF drives itself (a profile id).
    Escp {
        profile: String,
        wifi: Option<WifiConn>,
        usb: bool,
    },
    /// A printer set up on this computer (its queue name).
    Computer(String),
    /// Found on the network, not supported yet.
    Unsupported,
}

/// A row of the Printers step.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub key: String,
    pub kind: RowKind,
    pub title: String,
    pub line: String,
    /// ALPHA etc. next to the name.
    pub alpha: bool,
    /// Already added (a rerun): shown checked.
    pub added: bool,
}

/// The onboarding sheet's state.
pub struct Onboard {
    pub step: Step,
    /// Help › Set up OpenDTF again… (not a first launch).
    pub again: bool,
    /// Help › Quick tour: the tour alone.
    pub tour_only: bool,
    /// "Keep OpenDTF up to date automatically".
    pub updates: bool,
    /// The M1630 is on USB (`None`: not looked yet).
    pub m1630: Option<bool>,
    pub m1630_model: PrinterModel,
    /// Rows the user unchecked (supported finds start checked).
    pub unchecked: HashSet<String>,
    /// Unsupported finds the user checked: none can be (they're added on
    /// the computer instead).
    pub design_only: bool,
    /// The printers were committed (after the Printers step).
    pub committed: bool,
    /// Search printer models….
    pub query: rune::TextEdit,
    /// The picked model: `m1630-pro`, `m1630-original` or an Epson profile id.
    pub pick: Option<String>,
    pub conn: Conn,
    pub select: Option<&'static str>,
    /// Scenes and tests: whether the M1630 is "on USB".
    pub fake_m1630: Option<bool>,
}

impl Onboard {
    fn new(again: bool, updates: bool) -> Self {
        Onboard {
            step: Step::Welcome,
            again,
            tour_only: false,
            updates,
            m1630: None,
            m1630_model: PrinterModel::Pro,
            unchecked: HashSet::new(),
            design_only: false,
            committed: false,
            query: rune::TextEdit::new(""),
            pick: None,
            conn: Conn::Wifi,
            select: None,
            fake_m1630: None,
        }
    }
}

/// The models the search lists: brand, id, name, line.
pub fn models() -> Vec<(&'static str, String, String, String)> {
    let mut v = vec![
        (
            "Lancelot",
            "m1630-pro".to_string(),
            "M1630 Pro".to_string(),
            "13 in DTF roll · USB".to_string(),
        ),
        (
            "Lancelot",
            "m1630-original".to_string(),
            "M1630".to_string(),
            "The original M1630 · USB".to_string(),
        ),
    ];
    for p in profiles() {
        v.push((
            "Epson",
            p.id.clone(),
            p.file.printer.short_name.clone() + " Series",
            format!(
                "{} and the rest of the series · paper or sublimation",
                p.file.printer.short_name
            ),
        ));
    }
    v
}

/// The models matching a search (empty: all), in brand order.
pub fn search(query: &str) -> Vec<(&'static str, String, String, String)> {
    let q = query.trim().to_lowercase();
    models()
        .into_iter()
        .filter(|(brand, _, name, line)| {
            q.is_empty()
                || name.to_lowercase().contains(&q)
                || line.to_lowercase().contains(&q)
                || brand.to_lowercase().contains(&q)
        })
        .collect()
}

impl State {
    /// A fresh install's first launch.
    pub fn open_onboarding_first(&mut self) {
        self.onboard = Some(Onboard::new(false, self.welcome_updates));
    }

    /// Help › Set up OpenDTF again….
    pub fn open_onboarding_again(&mut self) {
        let mut o = Onboard::new(true, self.prefs.prefs.auto_install);
        if let Some(m) = self.prefs.prefs.printer_model {
            o.m1630_model = m;
        }
        self.onboard = Some(o);
    }

    /// Help › Quick tour.
    pub fn open_quick_tour(&mut self) {
        let mut o = Onboard::new(true, self.prefs.prefs.auto_install);
        o.step = Step::Done;
        o.tour_only = true;
        o.committed = true;
        self.onboard = Some(o);
    }

    /// The steps this run shows (ones with nothing to do are left out).
    pub fn onboard_steps(&self) -> Vec<Step> {
        let Some(o) = &self.onboard else {
            return Vec::new();
        };
        let any = self.onboard_added_any();
        let mut v = vec![Step::Welcome, Step::Printers];
        if !o.design_only && (!o.committed || self.onboard_connect_needed()) {
            v.push(Step::Connect);
        }
        if !o.design_only && (!o.committed || any) {
            v.push(Step::Media);
            v.push(Step::Check);
        }
        v.push(Step::Done);
        v
    }

    /// Anything to print on after the Printers step.
    fn onboard_added_any(&self) -> bool {
        (self.printer_tools() && self.prefs.prefs.printer_model.is_some())
            || !self.escp_printers().is_empty()
            || !self.sys_printers().is_empty()
    }

    /// The M1630 needs connecting: on Windows, not on OpenDTF's driver; on
    /// Linux, the USB rule missing.
    pub fn onboard_connect_needed(&self) -> bool {
        if !self.printer_tools() || self.prefs.prefs.printer_model.is_none() {
            return false;
        }
        if crate::windows() {
            return !matches!(
                crate::driver::peek().kind,
                Some(crate::driver::DriverKind::OpenDtf)
            );
        }
        cfg!(target_os = "linux") && !State::udev_rule_installed()
    }

    /// Look on USB and the network (and list this computer's printers).
    pub fn onboard_look(&mut self) {
        let fake = self.onboard.as_ref().and_then(|o| o.fake_m1630);
        let found = match fake {
            Some(f) => f,
            None if crate::headless() || cfg!(test) => false,
            // Listing USB devices only; nothing is opened.
            None => opendtf_usb::escp::usb_present(0x04b4, 0x00f1),
        };
        if let Some(o) = self.onboard.as_mut() {
            o.m1630 = Some(found);
        }
        self.escp.add = Some(crate::escp_ui::AddSheet::default());
        self.escp_look();
        self.refresh_sys_printers();
    }

    /// The Printers step's rows: the M1630, printers OpenDTF drives, this
    /// computer's printers it doesn't, then unsupported network finds.
    pub fn onboard_rows(&self) -> Vec<Row> {
        let Some(o) = &self.onboard else {
            return Vec::new();
        };
        let mut rows = Vec::new();
        let m1630_added = self.printer_tools() && self.prefs.prefs.printer_model.is_some();
        if o.m1630 == Some(true) || (o.again && m1630_added) {
            rows.push(Row {
                key: "m1630".into(),
                kind: RowKind::M1630,
                title: "Lancelot M1630".into(),
                line: if o.m1630 == Some(true) {
                    "USB · Supported".into()
                } else {
                    "Already added".into()
                },
                alpha: false,
                added: o.again && m1630_added,
            });
        }
        let mut seen: Vec<String> = Vec::new();
        if let Some(a) = &self.escp.add {
            if let Some(Ok(found)) = &a.found {
                for f in found {
                    match profile_for_model(&f.model) {
                        Some(p) => {
                            seen.push(p.id.clone());
                            let added = self.escp_printers().iter().any(|q| q.profile == p.id);
                            rows.push(Row {
                                key: format!("net-{}", f.addr),
                                kind: RowKind::Escp {
                                    profile: p.id.clone(),
                                    wifi: Some(WifiConn {
                                        ip: f.addr.to_string(),
                                        found_as: f.name.clone(),
                                        typed: false,
                                    }),
                                    usb: false,
                                },
                                title: f.name.clone(),
                                line: format!("Wi-Fi · {} · Supported", f.addr),
                                alpha: true,
                                added,
                            });
                        }
                        None => rows.push(Row {
                            key: format!("other-{}", f.addr),
                            kind: RowKind::Unsupported,
                            title: f.model.clone(),
                            line: format!(
                                "Wi-Fi · {} · Not supported yet. Use it as a printer on this \
                                 computer.",
                                f.addr
                            ),
                            alpha: false,
                            added: false,
                        }),
                    }
                }
            }
            for id in a.usb.iter().flatten() {
                if seen.contains(id) {
                    continue;
                }
                if let Some(p) = profile(id) {
                    seen.push(p.id.clone());
                    rows.push(Row {
                        key: format!("usb-{id}"),
                        kind: RowKind::Escp {
                            profile: p.id.clone(),
                            wifi: None,
                            usb: true,
                        },
                        title: p.network_name.clone(),
                        line: "USB · Supported".into(),
                        alpha: true,
                        added: self.escp_printers().iter().any(|q| q.profile == p.id),
                    });
                }
            }
        }
        // Printers already on OpenDTF's driver and not found now (a rerun).
        for p in self.escp_printers() {
            if !seen.contains(&p.profile) {
                rows.push(Row {
                    key: format!("escp-{}", p.id),
                    kind: RowKind::Escp {
                        profile: p.profile.clone(),
                        wifi: p.wifi.clone(),
                        usb: p.usb,
                    },
                    title: p.name.clone(),
                    line: format!("{} · Already added", p.connection_label()),
                    alpha: true,
                    added: true,
                });
            }
        }
        if let Some(Ok(list)) = self.sys_listed() {
            for q in list {
                let driven = self.escp_printers().iter().any(|e| {
                    e.profile().is_some_and(|pp| {
                        opendtf_protocol::netfind::same_model(&q.description, &pp.network_name)
                    })
                }) || seen.iter().any(|id| {
                    profile(id).is_some_and(|pp| {
                        opendtf_protocol::netfind::same_model(&q.description, &pp.network_name)
                    })
                });
                if driven {
                    continue;
                }
                rows.push(Row {
                    key: format!("sys-{}", q.name),
                    kind: RowKind::Computer(q.name.clone()),
                    title: q.description.clone(),
                    line: "Printer on this computer".into(),
                    alpha: false,
                    added: self.sys_printers().iter().any(|p| p.name == q.name),
                });
            }
        }
        rows
    }

    /// A row is checked (supported finds start checked; unsupported ones
    /// can't be).
    pub fn onboard_checked(&self, r: &Row) -> bool {
        let Some(o) = &self.onboard else {
            return false;
        };
        !matches!(r.kind, RowKind::Unsupported) && !o.unchecked.contains(&r.key)
    }

    pub fn onboard_toggle(&mut self, key: &str) {
        if let Some(o) = self.onboard.as_mut()
            && !o.unchecked.remove(key)
        {
            o.unchecked.insert(key.to_string());
        }
    }

    /// How many printers "Add N printers" adds.
    pub fn onboard_count(&self) -> usize {
        self.onboard_rows()
            .iter()
            .filter(|r| self.onboard_checked(r) && !r.added)
            .count()
    }

    /// Next: from Welcome look for printers; from Printers add the checked
    /// ones; then the steps that have something to do.
    pub fn onboard_next(&mut self) {
        let Some(step) = self.onboard.as_ref().map(|o| o.step) else {
            return;
        };
        match step {
            Step::Welcome => {
                self.set_onboard_step(Step::Printers);
                self.onboard_look();
            }
            Step::Printers => self.onboard_commit(),
            Step::Search => self.onboard_add_searched(),
            Step::Done => self.close_onboarding(false),
            s => {
                let steps = self.onboard_steps();
                let next = steps
                    .iter()
                    .position(|x| *x == s)
                    .and_then(|i| steps.get(i + 1))
                    .copied()
                    .unwrap_or(Step::Done);
                self.set_onboard_step(next);
            }
        }
    }

    pub fn onboard_back(&mut self) {
        let Some(step) = self.onboard.as_ref().map(|o| o.step) else {
            return;
        };
        if step == Step::Search {
            self.set_onboard_step(Step::Printers);
            return;
        }
        let steps = self.onboard_steps();
        if let Some(i) = steps.iter().position(|x| *x == step)
            && i > 0
        {
            self.set_onboard_step(steps[i - 1]);
        }
    }

    pub fn set_onboard_step(&mut self, step: Step) {
        if let Some(o) = self.onboard.as_mut() {
            o.step = step;
            o.select = None;
        }
    }

    /// The first-launch answer: printer tools, the model, updates. Starts
    /// the printer service (nothing moves before a click).
    fn onboard_answer(&mut self, m1630: Option<PrinterModel>, design_only: bool, updates: bool) {
        if self.welcome.is_some() {
            // A first launch: the answer the old welcome gave.
            self.welcome_updates = updates;
            match (design_only, m1630) {
                (true, _) => {
                    self.welcome = Some(false);
                    self.answer_welcome();
                }
                (false, Some(m)) => {
                    self.welcome_model = m;
                    self.welcome = Some(true);
                    self.answer_welcome();
                }
                // No M1630 found or kept: printer tools on, no model yet
                // ("Which printer is this?" asks when one connects).
                (false, None) => self.close_welcome(),
            }
            return;
        }
        self.set_prefs(|p| p.auto_install = updates);
        if design_only {
            self.set_prefs(|p| p.printer_tools = false);
        } else if let Some(m) = m1630 {
            if !self.printer_tools() {
                self.set_prefs(|p| p.printer_tools = true);
                self.start_printer_service();
            }
            if self.prefs.prefs.printer_model != Some(m) {
                self.set_printer_model(m);
            }
        }
    }

    /// Printers › Add N printers (or Continue).
    fn onboard_commit(&mut self) {
        let rows = self.onboard_rows();
        let Some(o) = &self.onboard else {
            return;
        };
        let (design_only, updates, model) = (o.design_only, o.updates, o.m1630_model);
        let mut m1630 = None;
        for r in &rows {
            if !self.onboard_checked(r) {
                continue;
            }
            match &r.kind {
                RowKind::M1630 => m1630 = Some(model),
                RowKind::Escp {
                    profile: id,
                    wifi,
                    usb,
                } if !design_only && !r.added => {
                    if let Some(p) = profile(id) {
                        self.add_escp(p, wifi.clone(), *usb);
                    }
                }
                RowKind::Computer(name) if !design_only && !r.added => {
                    self.add_sys_printer(name);
                }
                _ => {}
            }
        }
        self.onboard_answer(m1630, design_only, updates);
        self.close_add_printer();
        self.escp_refresh_status();
        if let Some(o) = self.onboard.as_mut() {
            o.committed = true;
        }
        let steps = self.onboard_steps();
        let next = steps
            .iter()
            .position(|x| *x == Step::Printers)
            .and_then(|i| steps.get(i + 1))
            .copied()
            .unwrap_or(Step::Done);
        self.set_onboard_step(next);
    }

    /// Search printer models… › Add printer.
    fn onboard_add_searched(&mut self) {
        let Some(o) = &self.onboard else {
            return;
        };
        let Some(pick) = o.pick.clone() else {
            return;
        };
        let conn = o.conn;
        match pick.as_str() {
            "m1630-pro" | "m1630-original" => {
                let m = if pick == "m1630-pro" {
                    PrinterModel::Pro
                } else {
                    PrinterModel::Original
                };
                if let Some(o) = self.onboard.as_mut() {
                    o.m1630 = Some(true);
                    o.m1630_model = m;
                    o.unchecked.remove("m1630");
                }
            }
            id => {
                let Some(p) = profile(id) else {
                    return;
                };
                match conn {
                    Conn::Wifi => {
                        // Added only once the printer says it's this model.
                        if !self.escp_typed_ok() {
                            self.message = Some(
                                "Check the address first: OpenDTF asks the printer for its model."
                                    .into(),
                            );
                            return;
                        }
                        let ip = self
                            .escp
                            .add
                            .as_ref()
                            .map(|a| a.ip.text.trim().to_string())
                            .unwrap_or_default();
                        self.add_escp(
                            p,
                            Some(WifiConn {
                                ip,
                                found_as: String::new(),
                                typed: true,
                            }),
                            false,
                        );
                    }
                    Conn::Usb | Conn::NotYet => self.add_escp(p, None, true),
                }
            }
        }
        self.set_onboard_step(Step::Printers);
    }

    /// Search: pick a model (an Epson's typed-address check uses its id).
    pub fn onboard_pick(&mut self, id: &str) {
        if let Some(o) = self.onboard.as_mut() {
            o.pick = Some(id.to_string());
        }
        if !id.starts_with("m1630") {
            if self.escp.add.is_none() {
                self.escp.add = Some(crate::escp_ui::AddSheet::default());
            }
            self.escp_typed_model(id);
            if let Some(a) = self.escp.add.as_mut() {
                a.pick = Some(Pick::Typed);
            }
        }
    }

    /// Skip setup, Esc, Start designing, or the tour's close.
    pub fn close_onboarding(&mut self, skipped: bool) {
        let Some(o) = self.onboard.take() else {
            return;
        };
        if !o.committed && self.welcome.is_some() {
            // As closing the old welcome: printer tools on, no model yet.
            self.welcome_updates = o.updates;
            self.close_welcome();
        }
        if self.escp.add.is_some() && !self.prefs.open {
            self.close_add_printer();
        }
        if skipped && !o.tour_only {
            self.message = Some("Setup skipped. Help › Set up OpenDTF again… anytime.".into());
        }
    }

    /// Media & ink › Ink in the printer for an Epson: sublimation (Mirror on)
    /// or Epson's own ink (Mirror off).
    pub fn onboard_set_ink(&mut self, id: &str, sublimation: bool) {
        self.edit_escp_printer(id, |q| {
            q.ink = if sublimation { "sublimation" } else { "epson" }.into();
            q.mirror = sublimation;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::escp_ui::EscpState;
    use std::net::Ipv4Addr;

    fn found(name: &str, ip: [u8; 4]) -> opendtf_protocol::netfind::Found {
        opendtf_protocol::netfind::Found {
            name: name.into(),
            model: name.into(),
            addr: Ipv4Addr::from(ip),
            services: vec!["_pdl-datastream._tcp".into()],
            raw_port: Some(9100),
        }
    }

    /// A first launch: an M1630 on USB, an ET-2803 and an HP on the
    /// network, a Canon on this computer.
    fn first() -> State {
        let mut s = State {
            welcome: Some(true),
            ..Default::default()
        };
        s.sys.fake = Some(crate::sysprint::fake_printers());
        s.escp.fake_found = Some(vec![
            found("EPSON ET-2800 Series", [192, 168, 1, 72]),
            found("HP OfficeJet Pro 9015e", [192, 168, 1, 41]),
        ]);
        s.escp.fake_usb = Some(Vec::new());
        s.open_onboarding_first();
        s.onboard.as_mut().unwrap().fake_m1630 = Some(true);
        s
    }

    /// Supported finds are checked, the HP isn't (it's added on the
    /// computer instead), the computer's own copy of the Epson isn't
    /// listed; Add 3 printers adds them and answers the first launch.
    #[test]
    fn the_printers_step_finds_and_adds() {
        let mut s = first();
        assert_eq!(s.onboard.as_ref().unwrap().step, Step::Welcome);
        s.onboard_next();
        assert_eq!(s.onboard.as_ref().unwrap().step, Step::Printers);
        let rows = s.onboard_rows();
        let titles: Vec<&str> = rows.iter().map(|r| r.title.as_str()).collect();
        assert!(titles.contains(&"Lancelot M1630"));
        assert!(titles.contains(&"EPSON ET-2800 Series"));
        assert!(titles.contains(&"Canon G3070 series"));
        assert!(titles.contains(&"HP OfficeJet Pro 9015e"));
        assert_eq!(
            titles.iter().filter(|t| t.contains("ET-2800")).count(),
            1,
            "the computer's Epson queue isn't listed again"
        );
        let hp = rows.iter().find(|r| r.title.starts_with("HP")).unwrap();
        assert!(!s.onboard_checked(hp));
        // Office laser and Canon on the computer, the Epson, the M1630.
        assert_eq!(s.onboard_count(), 4);
        s.onboard_toggle("sys-Office_laser");
        assert_eq!(s.onboard_count(), 3);
        // Nothing moved or started before this click.
        assert_eq!(s.welcome, Some(true));
        s.onboard_next();
        assert_eq!(s.welcome, None, "answered");
        assert!(s.printer_tools());
        assert_eq!(s.prefs.prefs.printer_model, Some(PrinterModel::Pro));
        assert_eq!(s.escp_printers().len(), 1);
        assert_eq!(s.sys_printers().len(), 1);
        assert!(s.onboard.as_ref().unwrap().committed);
        // Off Windows and Linux nothing needs connecting: Media & ink next.
        let next = s.onboard.as_ref().unwrap().step;
        assert!(matches!(next, Step::Media | Step::Connect), "{next:?}");
    }

    /// I only design for now: printer tools off, straight to Done.
    #[test]
    fn i_only_design_skips_to_done() {
        let mut s = first();
        s.onboard_next();
        s.onboard.as_mut().unwrap().design_only = true;
        s.onboard_next();
        assert!(!s.printer_tools());
        assert_eq!(s.onboard.as_ref().unwrap().step, Step::Done);
        assert!(s.escp_printers().is_empty());
        assert_eq!(
            s.onboard_steps(),
            vec![Step::Welcome, Step::Printers, Step::Done]
        );
    }

    /// Skip setup keeps printer tools on (as closing the old welcome did),
    /// adds nothing and says how to come back.
    #[test]
    fn skip_setup_keeps_printer_tools_on() {
        let mut s = first();
        s.onboard_next();
        s.close_onboarding(true);
        assert!(s.onboard.is_none());
        assert!(s.printer_tools());
        assert_eq!(s.prefs.prefs.printer_model, None);
        assert!(s.escp_printers().is_empty());
        assert_eq!(
            s.message.as_deref(),
            Some("Setup skipped. Help › Set up OpenDTF again… anytime.")
        );
    }

    /// Nothing found: Continue is allowed and opens the app as usual.
    #[test]
    fn nothing_found_continues() {
        let mut s = State {
            welcome: Some(true),
            ..Default::default()
        };
        s.sys.fake = Some(Vec::new());
        s.escp.fake_found = Some(Vec::new());
        s.escp.fake_usb = Some(Vec::new());
        s.open_onboarding_first();
        s.onboard.as_mut().unwrap().fake_m1630 = Some(false);
        s.onboard_next();
        assert!(s.onboard_rows().is_empty());
        assert_eq!(s.onboard_count(), 0);
        s.onboard_next();
        assert!(s.printer_tools());
        assert_eq!(s.onboard.as_ref().unwrap().step, Step::Done);
    }

    /// Search printer models…: the M1630 original, or an Epson by typed
    /// address (added only once the printer says it's that model).
    #[test]
    fn search_adds_a_model() {
        assert_eq!(search("et-28").len(), 1);
        assert_eq!(search("").len(), models().len());
        assert!(search("lancelot").len() >= 2);
        let mut s = first();
        s.onboard.as_mut().unwrap().fake_m1630 = Some(false);
        s.onboard_next();
        s.set_onboard_step(Step::Search);
        s.onboard_pick("m1630-original");
        s.onboard_next();
        assert_eq!(s.onboard.as_ref().unwrap().step, Step::Printers);
        assert!(s.onboard_rows().iter().any(|r| r.kind == RowKind::M1630));
        s.set_onboard_step(Step::Search);
        s.onboard_pick("epson-et2800");
        s.escp.add.as_mut().unwrap().ip = rune::TextEdit::new("192.168.1.72");
        s.onboard_next();
        assert!(s.escp_printers().is_empty(), "not checked yet");
        s.escp_check_typed();
        s.onboard_next();
        assert_eq!(s.escp_printers().len(), 1);
        assert!(s.escp_printers()[0].wifi.as_ref().unwrap().typed);
        s.onboard_next();
        assert_eq!(s.prefs.prefs.printer_model, Some(PrinterModel::Original));
    }

    /// Set up OpenDTF again…: today's printers are listed checked as
    /// already added; nothing is added twice.
    #[test]
    fn running_it_again_lists_todays_printers() {
        let mut s = first();
        s.onboard_next();
        s.onboard_next();
        s.close_onboarding(false);
        let n = s.escp_printers().len();
        s.open_onboarding_again();
        s.onboard_next();
        let rows = s.onboard_rows();
        assert!(rows.iter().any(|r| r.kind == RowKind::M1630 && r.added));
        assert!(
            rows.iter()
                .any(|r| matches!(r.kind, RowKind::Escp { .. }) && r.added)
        );
        assert_eq!(s.onboard_count(), 0);
        s.onboard_next();
        assert_eq!(s.escp_printers().len(), n);
        let _ = EscpState::Ready;
    }

    fn app(s: State) -> rune::Runtime<State> {
        let mut rt = rune::Runtime::new(
            s,
            crate::view::view,
            (1440.0, 900.0),
            rune::Env::new(true, 1.0),
        );
        rt.invalidate();
        for _ in 0..20 {
            rt.frame(1.0 / 60.0);
        }
        rt
    }

    fn has(rt: &rune::Runtime<State>, key: &str) -> bool {
        rt.elements()
            .into_iter()
            .any(|e| !e.exiting && e.key.as_deref() == Some(key))
    }

    fn texts(rt: &rune::Runtime<State>) -> String {
        rt.elements()
            .into_iter()
            .filter_map(|e| e.text.clone())
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The sheet's wording, step by step; Help has Set up OpenDTF again…
    /// and Quick tour.
    #[test]
    fn the_sheet_shows_each_step() {
        std::thread::Builder::new()
            .stack_size(64 << 20)
            .spawn(|| {
                let s = first();
                let rt = app(s);
                let t = texts(&rt);
                assert!(t.contains("Welcome to OpenDTF"), "{t}");
                assert!(t.contains("Lay out DTF and paper sheets, edit artwork, and print on your printer. No other software needed."));
                assert!(t.contains("Keep OpenDTF up to date automatically"));
                assert!(has(&rt, "onboard-next") && has(&rt, "onboard-skip"));
                let mut s = rt.state;
                s.onboard_next();
                let rt = app(s);
                let t = texts(&rt);
                assert!(t.contains("Let's find your printers"));
                assert!(t.contains("USB · Supported"));
                assert!(t.contains("Wi-Fi · 192.168.1.72 · Supported"));
                assert!(t.contains("Not supported yet. Use it as a printer on this computer."));
                assert!(t.contains("Add 4 printers"), "{t}");
                assert!(t.contains("I only design for now"));
                let mut s = rt.state;
                s.onboard_next();
                s.set_onboard_step(Step::Check);
                let rt = app(s);
                let t = texts(&rt);
                assert!(t.contains("Print a check page"));
                assert!(has(&rt, "onboard-nozzle") && has(&rt, "onboard-test-page") && has(&rt, "onboard-size-test"));
                assert!(t.contains("Skip for now"));
                let mut s = rt.state;
                s.set_onboard_step(Step::Done);
                let rt = app(s);
                assert!(has(&rt, "onboard-tour") && has(&rt, "onboard-start"));
                assert!(texts(&rt).contains("You're all set"));
            })
            .unwrap()
            .join()
            .unwrap();
        let s = State::default();
        let all = crate::menus::items(&s, false);
        let titles: Vec<&str> = all.iter().map(|i| i.title()).collect();
        assert!(titles.contains(&"Set up OpenDTF again…"));
        assert!(titles.contains(&"Quick tour"));
    }

    /// Ink in the printer sets Mirror (sublimation on, Epson ink off).
    #[test]
    fn ink_sets_mirror() {
        let mut s = first();
        s.onboard_next();
        s.onboard_next();
        let id = s.escp_printers()[0].id.clone();
        s.onboard_set_ink(&id, true);
        assert!(s.escp_printers()[0].mirror);
        s.onboard_set_ink(&id, false);
        assert!(!s.escp_printers()[0].mirror);
        assert_eq!(s.escp_printers()[0].ink, "epson");
    }
}
