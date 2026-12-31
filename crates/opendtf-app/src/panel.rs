//! The printer's front-panel keys and the Film Cutting Switch while the
//! printer is idle and Ready (`tools/capture010/CAPTURE010.md` §6).
//!
//! The firmware acts on no key: OpenDTF does everything, on the printer
//! service thread (`device.rs`), which holds the device while idle and
//! calls [`PanelKeys::tick`] every [`TICK`]. A key or switch press becomes
//! a [`PanelAction`] that the UI runs through its existing, checked
//! actions under the print worker's busy flag (so the status bar shows it
//! like a toolbar action). Nothing here moves anything itself.
//!
//! Key map at the Ready screen (bottom line: "Menu" right, "Home" left
//! while the carriage is away):
//!
//! | Key    | Action |
//! |--------|--------|
//! | LEFT   | carriage AWAY: tap = the jog step, held = one fluid move to the travel limit until released |
//! | RIGHT  | carriage toward home (only when away): tap = the jog step, held = until released; reaching home caps 1.5 s later |
//! | DOWN   | film forward: tap = the feed step, held = until released |
//! | UP     | film back (from home; as freely as forward): tap = the feed step, held = until released |
//! | ENTER  | the OpenDTF panel menu |
//! | RETURN | Home & cap when the carriage is away; nothing at home |
//!
//! A tap is one step; an arrow still held after [`HOLD_AFTER`] becomes one
//! fluid move ([`PanelAction::Hold`]) that runs until the key is released,
//! like the vendor's driver (CAPTURE014). The worker reads the key itself
//! and stops the motor on the first released read. During a print the driver handles RETURN / ENTER (cancel,
//! `opendtf_usb::control::JobControl::panel_key`); every other key is
//! ignored while anything runs.

use std::time::Duration;

use opendtf_protocol::display::{centred, ready_screen_at, soft_labels};
use opendtf_usb::keys::{CutSwitch, Key, KeyState};
use opendtf_usb::printer::{Printer, PrinterError};

/// Service loop period while the panel is polled (the cut switch is read
/// every tick: a short press lasts well under 100 ms, live test 2026-12-19).
pub const TICK: Duration = Duration::from_millis(40);
/// Key poll period (the vendor polls 400D every ≈ 80 ms).
pub const KEY_EVERY: Duration = Duration::from_millis(80);
/// A held arrow repeats at most this often (ENTER/RETURN never repeat; the
/// arrows become a fluid hold first, see [`HOLD_AFTER`]).
pub const REPEAT_EVERY: Duration = Duration::from_millis(250);
/// An arrow still held this long after its press is a hold (one fluid
/// move); released sooner, it is a tap (one step).
pub const HOLD_AFTER: Duration = Duration::from_millis(250);
/// Panel refresh (and carriage position read) while idle.
pub const REFRESH_EVERY: Duration = Duration::from_millis(1500);
/// Panel heartbeat (session frame), as Colorbox.
pub const HEARTBEAT_EVERY: Duration = Duration::from_secs(3);
/// How long a short panel note stays up.
pub const NOTE_FOR: Duration = Duration::from_millis(2500);
/// The carriage counts as home within this (the driver's home tolerance).
const HOME_TOL: i32 = 15;

/// What a panel key or the cut switch asks the app to run.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PanelAction {
    /// Carriage by mm (positive = away from home).
    Jog(f64),
    /// Film forward by mm.
    Feed(f64),
    /// Film back by mm.
    FeedBack(f64),
    HomeAndCap,
    NozzleCheck,
    Clean,
    /// "Cut film" from the menu: the existing Cut film now (feeds + cut).
    Cut,
    /// The Film Cutting Switch: cut where the film is (no feeds).
    ManualCut,
    /// An arrow held down: one fluid move until the key is released
    /// (CAPTURE014: start on press, stop on the first released poll).
    Hold(crate::print::HoldMove),
}

impl PanelAction {
    /// The panel title while it runs (the vendor's status words).
    pub fn panel_title(self) -> &'static str {
        match self {
            PanelAction::Jog(_) | PanelAction::HomeAndCap => "Move X",
            PanelAction::Hold(m) if m.carriage() => "Move X",
            PanelAction::Feed(_) | PanelAction::FeedBack(_) | PanelAction::Hold(_) => "Move Y",
            PanelAction::NozzleCheck => "Nozzle check",
            PanelAction::Clean => "Clean...",
            PanelAction::Cut | PanelAction::ManualCut => "Cutting...",
        }
    }
}

/// The OpenDTF panel menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuItem {
    NozzleCheck,
    HeadClean,
    CutFilm,
    HomeAndCap,
    Back,
}

pub const MENU: [MenuItem; 5] = [
    MenuItem::NozzleCheck,
    MenuItem::HeadClean,
    MenuItem::CutFilm,
    MenuItem::HomeAndCap,
    MenuItem::Back,
];

impl MenuItem {
    pub fn label(self) -> &'static str {
        match self {
            MenuItem::NozzleCheck => "Nozzle check",
            MenuItem::HeadClean => "Head clean",
            MenuItem::CutFilm => "Cut film",
            MenuItem::HomeAndCap => "Home & cap",
            MenuItem::Back => "Back",
        }
    }

    /// The action it runs (after its confirm screen); `None` for Back.
    pub fn action(self) -> Option<PanelAction> {
        match self {
            MenuItem::NozzleCheck => Some(PanelAction::NozzleCheck),
            MenuItem::HeadClean => Some(PanelAction::Clean),
            MenuItem::CutFilm => Some(PanelAction::Cut),
            MenuItem::HomeAndCap => Some(PanelAction::HomeAndCap),
            MenuItem::Back => None,
        }
    }

    /// One line on the confirm screen: what it moves or uses.
    fn detail(self) -> &'static str {
        match self {
            MenuItem::NozzleCheck => "Prints 1 pass",
            MenuItem::HeadClean => "Pump 18 s, wipe",
            MenuItem::CutFilm => "Feed 100,cut,-60",
            MenuItem::HomeAndCap => "Carriage home",
            MenuItem::Back => "",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Ready,
    /// The menu, cursor on `MENU[i]`.
    Menu(usize),
    /// "Start …?" for an item that moves or uses ink.
    Confirm(MenuItem),
}

/// What the key handler needs to know about the printer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ctx {
    /// The carriage is away from home (latched position > 15 counts).
    pub away: bool,
    /// The carriage is at the far travel limit (LEFT does nothing).
    pub at_far_limit: bool,
    pub jog_mm: f64,
    pub feed_mm: f64,
}

/// The panel's screens and the key → action map (pure, no I/O).
#[derive(Debug, Clone, PartialEq)]
pub struct Panel {
    pub screen: Screen,
    /// A short note on top of the screen, until this time.
    note: Option<(String, Duration)>,
}

impl Default for Panel {
    fn default() -> Self {
        Self {
            screen: Screen::Ready,
            note: None,
        }
    }
}

impl Panel {
    /// Show `text` for [`NOTE_FOR`].
    pub fn note(&mut self, text: &str, now: Duration) {
        self.note = Some((text.to_string(), now + NOTE_FOR));
    }

    pub fn note_text(&self, now: Duration) -> Option<&str> {
        self.note
            .as_ref()
            .filter(|(_, until)| now < *until)
            .map(|(t, _)| t.as_str())
    }

    /// A key press (or a confirmed repeat). Returns the action to run.
    pub fn key(&mut self, k: Key, cx: &Ctx, now: Duration) -> Option<PanelAction> {
        self.note = None;
        match self.screen {
            Screen::Ready => match k {
                Key::Left if cx.at_far_limit => {
                    self.note("At the far limit", now);
                    None
                }
                Key::Left => Some(PanelAction::Jog(cx.jog_mm)),
                Key::Right if cx.away => Some(PanelAction::Jog(-cx.jog_mm)),
                Key::Right => None,
                Key::Down => Some(PanelAction::Feed(cx.feed_mm)),
                Key::Up if cx.away => {
                    self.note("Home first", now);
                    None
                }
                Key::Up => Some(PanelAction::FeedBack(cx.feed_mm)),
                Key::Enter => {
                    self.screen = Screen::Menu(0);
                    None
                }
                Key::Return if cx.away => Some(PanelAction::HomeAndCap),
                Key::Return => None,
            },
            Screen::Menu(i) => {
                match k {
                    Key::Up => self.screen = Screen::Menu(i.saturating_sub(1)),
                    Key::Down => self.screen = Screen::Menu((i + 1).min(MENU.len() - 1)),
                    Key::Enter => {
                        self.screen = match MENU[i] {
                            MenuItem::Back => Screen::Ready,
                            item => Screen::Confirm(item),
                        }
                    }
                    Key::Return => self.screen = Screen::Ready,
                    Key::Left | Key::Right => {}
                }
                None
            }
            Screen::Confirm(item) => match k {
                Key::Enter => {
                    self.screen = Screen::Ready;
                    item.action()
                }
                Key::Return => {
                    let i = MENU.iter().position(|m| *m == item).unwrap_or(0);
                    self.screen = Screen::Menu(i);
                    None
                }
                _ => None,
            },
        }
    }

    /// The four panel lines.
    pub fn lines(&self, margin_mm: f32, away: bool, now: Duration) -> [String; 4] {
        if let Some(t) = self.note_text(now) {
            // One centred line per `\n` (16 columns each).
            let mut parts = t.split('\n');
            return std::array::from_fn(|_| parts.next().map(centred).unwrap_or_default());
        }
        match self.screen {
            Screen::Ready => ready_screen_at(margin_mm, away),
            Screen::Menu(i) => {
                let first = i.saturating_sub(3);
                std::array::from_fn(|row| {
                    let n = first + row;
                    MENU.get(n).map_or(String::new(), |m| {
                        format!("{}{}", if n == i { '>' } else { ' ' }, m.label())
                    })
                })
            }
            Screen::Confirm(item) => [
                centred(&format!("{}?", item.label())),
                item.detail().to_string(),
                String::new(),
                soft_labels("Back", "Start"),
            ],
        }
    }
}

/// Press / hold logic on top of the latched key register.
///
/// A press counts only after `0x400D` was seen idle since the last one (so
/// a key latched while something else ran, or the extra report a held key
/// leaves after its last acknowledge, never acts). A held arrow may repeat
/// after [`REPEAT_EVERY`]: the caller confirms it by reading again right
/// after the acknowledge ([`Gate::MaybeRepeat`]).
#[derive(Debug, Clone, Default)]
pub struct KeyGate {
    armed: bool,
    last: Option<(Key, Duration)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gate {
    Press(Key),
    MaybeRepeat(Key),
    Ignore,
}

impl KeyGate {
    pub fn see(&mut self, k: Option<Key>, now: Duration) -> Gate {
        match k {
            None => {
                self.armed = true;
                Gate::Ignore
            }
            Some(k) if self.armed => {
                self.armed = false;
                Gate::Press(k)
            }
            Some(k) => match self.last {
                Some((lk, t))
                    if lk == k && k.repeats() && now.saturating_sub(t) >= REPEAT_EVERY =>
                {
                    Gate::MaybeRepeat(k)
                }
                _ => Gate::Ignore,
            },
        }
    }

    /// The key acted (a press or a confirmed repeat).
    pub fn acted(&mut self, k: Key, now: Duration) {
        self.armed = false;
        self.last = Some((k, now));
    }

    /// The device was out of our hands. `ours` = for an action this panel
    /// asked for (a held arrow may then repeat); otherwise any key still
    /// latched is stale.
    pub fn lost(&mut self, ours: bool) {
        self.armed = false;
        if !ours {
            self.last = None;
        }
    }
}

/// Settings the service passes in on every tick.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Config {
    pub margin_mm: f32,
    pub jog_mm: f64,
    pub feed_mm: f64,
    /// Preferences → "Manual cutter (Film Cutting Switch)".
    pub manual_cutter: bool,
    /// The printer's calibrated far limit (counts).
    pub max_target: i32,
}

/// The idle-panel service: keys, the cut switch, the screens, refresh.
#[derive(Debug, Default)]
pub struct PanelKeys {
    pub panel: Panel,
    gate: KeyGate,
    cut: CutSwitch,
    /// Latched carriage position (read at refresh and after regaining the
    /// device).
    pos: Option<i32>,
    last_keys: Option<Duration>,
    last_refresh: Option<Duration>,
    last_beat: Option<Duration>,
    /// What is on the panel now (redrawn when it changes).
    shown: Option<[String; 4]>,
    /// The device was out of our hands since the last tick.
    regain: bool,
    /// An arrow pressed at the Ready screen, waiting to see whether it is a
    /// tap or a hold.
    pending: Option<(Key, Duration)>,
    /// The last action was a fluid hold: once it ends, the arrow (maybe
    /// still down) must be released before anything acts again; it never
    /// turns into tap steps.
    after_hold: bool,
    /// A hold this panel asked for ran (it ends on the key's release):
    /// nothing acts again until the key register reads idle.
    need_idle: bool,
}

impl PanelKeys {
    pub fn new() -> Self {
        Self {
            regain: true,
            ..Self::default()
        }
    }

    /// The service let go of the device (a job, maintenance, start-up, a
    /// manual action or another program). `ours` = it runs an action this
    /// panel asked for.
    pub fn lost(&mut self, ours: bool) {
        // After a hold the key that ran it never repeats as taps.
        let was_hold = std::mem::take(&mut self.after_hold);
        self.gate.lost(ours && !was_hold);
        // After a hold of ours the key must read idle before anything acts
        // again: a key still down never chains into another hold.
        self.need_idle |= ours && was_hold;
        self.regain = true;
        self.pending = None;
        self.shown = None;
        self.pos = None;
        if !ours {
            self.panel.screen = Screen::Ready;
        }
    }

    pub fn note(&mut self, text: &str, now: Duration) {
        self.panel.note(text, now);
    }

    fn ctx(&self, cfg: &Config) -> Ctx {
        let pos = self.pos.unwrap_or(0);
        Ctx {
            away: pos > HOME_TOL,
            at_far_limit: pos + HOME_TOL >= cfg.max_target,
            jog_mm: cfg.jog_mm,
            feed_mm: cfg.feed_mm,
        }
    }

    /// One service tick on the open, idle, Ready printer: the cut switch
    /// every tick, the keys every [`KEY_EVERY`], the panel when it changes
    /// or every [`REFRESH_EVERY`]. Returns an action for the app to run
    /// (the panel then shows its title).
    pub fn tick(
        &mut self,
        p: &mut Printer,
        cfg: &Config,
    ) -> Result<Option<PanelAction>, PrinterError> {
        let now = p.now();
        if std::mem::take(&mut self.regain) {
            // The hold-off after any busy period starts now.
            self.cut.busy(now);
            self.last_keys = None;
            self.last_refresh = None;
        }
        let mut action = None;
        // The Film Cutting Switch (level input: debounced, once per press).
        if p.poll_cut_switch(&mut self.cut, false)?.fired {
            if cfg.manual_cutter {
                action = Some(PanelAction::ManualCut);
            } else {
                self.panel.note("Manual cutter\nis off", now);
            }
        }
        if self.pos.is_none() || self.last_refresh.is_none_or(|t| now - t >= REFRESH_EVERY) {
            self.pos = Some(p.position()?);
            self.last_refresh = Some(now);
            // Nothing of ours runs: a feed motor that isn't idle is stopped.
            if let Some(st) = p.stop_stray_feed()? {
                crate::support::error(format!(
                    "feed motor running with nothing of OpenDTF's running (40a0={st:#04x}): stop sent"
                ));
                self.panel.note("Film stopped", now);
            }
            // Redraw (the panel falls back to "Offline Mode" if not refreshed).
            self.shown = None;
        }
        if action.is_none()
            && let Some((k, at)) = self.pending
            && self
                .last_keys
                .is_none_or(|t| now - t >= Duration::from_millis(40))
        {
            // Tap or hold? The key is reported again after each acknowledge
            // while it stays down.
            self.last_keys = Some(now);
            match p.poll_key_state()? {
                KeyState::Pressed(k2) if k2 == k => {
                    if now - at >= HOLD_AFTER {
                        self.pending = None;
                        self.gate.acted(k, now);
                        let cx = self.ctx(cfg);
                        action = hold_of(self.panel.key(k, &cx, now));
                        self.after_hold = matches!(action, Some(PanelAction::Hold(_)));
                    }
                }
                st => {
                    // Released (or another value): a tap, one step.
                    self.pending = None;
                    self.gate.see(
                        match st {
                            KeyState::Pressed(k2) => Some(k2),
                            _ => None,
                        },
                        now,
                    );
                    self.gate.acted(k, now);
                    let cx = self.ctx(cfg);
                    action = self.panel.key(k, &cx, now);
                }
            }
        } else if action.is_none() && self.last_keys.is_none_or(|t| now - t >= KEY_EVERY) {
            self.last_keys = Some(now);
            let state = p.poll_key_state()?;
            if state == KeyState::Idle {
                self.need_idle = false;
            }
            let gate = if self.need_idle {
                // After a hold of ours: only the idle read counts; it arms
                // the next press.
                match state {
                    KeyState::Idle => self.gate.see(None, now),
                    _ => Gate::Ignore,
                }
            } else {
                match state {
                    KeyState::Pressed(k) => self.gate.see(Some(k), now),
                    KeyState::Idle => self.gate.see(None, now),
                    // Not a key code: never acknowledged, never acted on,
                    // and not idle either.
                    KeyState::Other(_) => Gate::Ignore,
                }
            };
            let act = match gate {
                Gate::Press(k) => Some(k),
                Gate::MaybeRepeat(k) => {
                    // Held = reported again right after the acknowledge.
                    p.sleep(Duration::from_millis(30));
                    match p.poll_key()? {
                        Some(k2) if k2 == k => Some(k),
                        other => {
                            self.gate.see(other, now);
                            None
                        }
                    }
                }
                Gate::Ignore => None,
            };
            if let Some(k) = act {
                let arrow = matches!(k, Key::Left | Key::Right | Key::Down | Key::Up);
                let ready = self.panel.screen == Screen::Ready;
                if arrow && ready && matches!(gate, Gate::Press(_)) {
                    // Wait for the next reads: a tap or a hold.
                    self.pending = Some((k, now));
                } else if arrow && ready {
                    // Still held since before (a tap, then held: its step
                    // ran meanwhile): one fluid hold, never repeated taps.
                    self.gate.acted(k, now);
                    let cx = self.ctx(cfg);
                    action = hold_of(self.panel.key(k, &cx, now));
                    self.after_hold = matches!(action, Some(PanelAction::Hold(_)));
                } else {
                    self.gate.acted(k, now);
                    let cx = self.ctx(cfg);
                    action = self.panel.key(k, &cx, now);
                }
            }
        }
        let away = self.ctx(cfg).away;
        let lines = match action {
            Some(a) => [
                centred(a.panel_title()),
                String::new(),
                String::new(),
                String::new(),
            ],
            None => self.panel.lines(cfg.margin_mm, away, now),
        };
        if self.shown.as_ref() != Some(&lines) {
            p.show([&lines[0], &lines[1], &lines[2], &lines[3]])?;
            self.shown = Some(lines);
        }
        if self.last_beat.is_none_or(|t| now - t >= HEARTBEAT_EVERY) {
            self.last_beat = Some(now);
            p.panel_heartbeat()?;
        }
        Ok(action)
    }
}

/// The fluid hold for an arrow's step action (the same checks: far limit,
/// home first, …). `None` when the step itself is refused.
fn hold_of(step: Option<PanelAction>) -> Option<PanelAction> {
    use crate::print::HoldMove;
    let step = step?;
    if !crate::print::FLUID_FILM_HOLDS
        && matches!(step, PanelAction::Feed(_) | PanelAction::FeedBack(_))
    {
        // Held film: the bounded step again (it repeats while held).
        return Some(step);
    }
    Some(PanelAction::Hold(match step {
        PanelAction::Jog(mm) if mm > 0.0 => HoldMove::CarriageAway,
        PanelAction::Jog(_) => HoldMove::CarriageHome,
        PanelAction::Feed(_) => HoldMove::FilmForward,
        PanelAction::FeedBack(_) => HoldMove::FilmBack,
        _ => return None,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::print::{ManualOp, run_manual};
    use opendtf_usb::control::JobControl;
    use opendtf_usb::sim_wire::{SimHandle, sim_printer};

    const T: Duration = Duration::ZERO;

    fn cx(away: bool) -> Ctx {
        Ctx {
            away,
            at_far_limit: false,
            jog_mm: 20.0,
            feed_mm: 5.0,
        }
    }

    #[test]
    fn ready_keys_map_to_bounded_actions() {
        let mut p = Panel::default();
        let home = cx(false);
        let away = cx(true);
        assert_eq!(p.key(Key::Left, &home, T), Some(PanelAction::Jog(20.0)));
        assert_eq!(p.key(Key::Right, &away, T), Some(PanelAction::Jog(-20.0)));
        assert_eq!(p.key(Key::Right, &home, T), None, "already home");
        assert_eq!(p.key(Key::Down, &home, T), Some(PanelAction::Feed(5.0)));
        assert_eq!(p.key(Key::Up, &home, T), Some(PanelAction::FeedBack(5.0)));
        assert_eq!(p.key(Key::Up, &away, T), None);
        assert_eq!(p.note_text(T), Some("Home first"));
        assert_eq!(p.key(Key::Return, &away, T), Some(PanelAction::HomeAndCap));
        assert_eq!(p.key(Key::Return, &home, T), None);
        let limit = Ctx {
            at_far_limit: true,
            ..away
        };
        assert_eq!(p.key(Key::Left, &limit, T), None);
        assert_eq!(p.note_text(T), Some("At the far limit"));
        assert_eq!(p.note_text(NOTE_FOR), None, "notes expire");
        assert_eq!(p.screen, Screen::Ready);
    }

    #[test]
    fn the_ready_screen_shows_menu_and_home_labels() {
        let p = Panel::default();
        assert_eq!(p.lines(105.0, false, T)[3], "            Menu");
        assert_eq!(p.lines(105.0, true, T)[3], "Home        Menu");
    }

    #[test]
    fn the_menu_navigates_confirms_and_goes_back() {
        let mut p = Panel::default();
        let c = cx(false);
        assert_eq!(p.key(Key::Enter, &c, T), None);
        assert_eq!(p.screen, Screen::Menu(0));
        assert_eq!(p.lines(0.0, false, T)[0], ">Nozzle check");
        // UP at the top stays; arrows sideways do nothing.
        p.key(Key::Up, &c, T);
        p.key(Key::Left, &c, T);
        assert_eq!(p.screen, Screen::Menu(0));
        for _ in 0..10 {
            p.key(Key::Down, &c, T);
        }
        assert_eq!(p.screen, Screen::Menu(4), "clamped at Back");
        let l = p.lines(0.0, false, T);
        assert_eq!(l[3], ">Back");
        assert_eq!(l[0], " Head clean", "the window scrolls");
        // Back → Ready.
        assert_eq!(p.key(Key::Enter, &c, T), None);
        assert_eq!(p.screen, Screen::Ready);
        // Every item asks first; RETURN on the confirm goes back to it.
        for (i, item) in MENU.iter().enumerate().take(4) {
            let mut p = Panel {
                screen: Screen::Menu(i),
                ..Panel::default()
            };
            assert_eq!(p.key(Key::Enter, &c, T), None);
            assert_eq!(p.screen, Screen::Confirm(*item));
            assert_eq!(p.lines(0.0, false, T)[3], "Back       Start");
            assert_eq!(p.key(Key::Down, &c, T), None);
            assert_eq!(p.key(Key::Return, &c, T), None);
            assert_eq!(p.screen, Screen::Menu(i));
            p.key(Key::Enter, &c, T);
            assert_eq!(p.key(Key::Enter, &c, T), item.action());
            assert_eq!(p.screen, Screen::Ready);
        }
        // RETURN in the menu → Ready.
        let mut p = Panel {
            screen: Screen::Menu(2),
            ..Panel::default()
        };
        p.key(Key::Return, &c, T);
        assert_eq!(p.screen, Screen::Ready);
    }

    #[test]
    fn the_gate_acts_on_presses_and_only_on_confirmed_holds() {
        let ms = Duration::from_millis;
        let mut g = KeyGate::default();
        // A key latched before we ever saw idle: stale.
        assert_eq!(g.see(Some(Key::Left), ms(0)), Gate::Ignore);
        assert_eq!(g.see(None, ms(80)), Gate::Ignore);
        assert_eq!(g.see(Some(Key::Left), ms(160)), Gate::Press(Key::Left));
        g.acted(Key::Left, ms(160));
        // Reported again within 250 ms: ignored.
        assert_eq!(g.see(Some(Key::Left), ms(240)), Gate::Ignore);
        assert_eq!(
            g.see(Some(Key::Left), ms(420)),
            Gate::MaybeRepeat(Key::Left)
        );
        // ENTER never repeats; a different key needs idle first.
        g.acted(Key::Enter, ms(500));
        assert_eq!(g.see(Some(Key::Enter), ms(900)), Gate::Ignore);
        assert_eq!(g.see(Some(Key::Down), ms(980)), Gate::Ignore);
        // Something else ran (maintenance): nothing repeats afterwards.
        g.acted(Key::Left, ms(1_000));
        g.lost(false);
        assert_eq!(g.see(Some(Key::Left), ms(5_000)), Gate::Ignore);
        // Our own jog ran: the held key may repeat.
        g.acted(Key::Left, ms(6_000));
        g.lost(true);
        assert_eq!(
            g.see(Some(Key::Left), ms(7_000)),
            Gate::MaybeRepeat(Key::Left)
        );
    }

    // ── on the simulator ─────────────────────────────────────────────

    fn cfg(manual_cutter: bool) -> Config {
        Config {
            margin_mm: 105.0,
            jog_mm: 50.0,
            feed_mm: 5.0,
            manual_cutter,
            max_target: 13_000,
        }
    }

    /// Tick until an action comes out (or `n` ticks).
    fn run_ticks(k: &mut PanelKeys, p: &mut Printer, c: &Config, n: usize) -> Option<PanelAction> {
        for _ in 0..n {
            if let Some(a) = k.tick(p, c).unwrap() {
                return Some(a);
            }
            p.sleep(TICK);
        }
        None
    }

    /// What the app does with a panel action on the worker (the busy
    /// period), on the same simulated printer.
    fn run_action(p: &mut Printer, a: PanelAction) -> Result<(), String> {
        let op = match a {
            PanelAction::Jog(mm) => ManualOp::Jog(mm),
            PanelAction::Feed(mm) => ManualOp::Feed(mm),
            PanelAction::FeedBack(mm) => ManualOp::FeedBack(mm),
            PanelAction::HomeAndCap => ManualOp::HomeAndCap,
            PanelAction::ManualCut => ManualOp::ManualCut,
            PanelAction::Hold(m) => ManualOp::PanelHold(m),
            other => panic!("not a manual op: {other:?}"),
        };
        run_manual(p, op, &mut |_| {}, &JobControl::new())
    }

    /// What a held ↓ gives the app: the fluid hold when they're on, else
    /// the bounded step. Returns the fluid hold, to test the worker's side.
    fn film_hold(a: PanelAction) -> PanelAction {
        use crate::print::{FLUID_FILM_HOLDS, HoldMove};
        if FLUID_FILM_HOLDS {
            assert_eq!(a, PanelAction::Hold(HoldMove::FilmForward));
        } else {
            assert_eq!(a, PanelAction::Feed(5.0), "the bounded step");
        }
        PanelAction::Hold(HoldMove::FilmForward)
    }

    /// Fluid film holds off: a held ↓ repeats the bounded step (each ends
    /// by itself: no stop request at all) and stops stepping on release.
    #[test]
    fn with_fluid_film_holds_off_a_held_down_repeats_bounded_steps() {
        if crate::print::FLUID_FILM_HOLDS {
            return;
        }
        let (mut p, sim, mut k) = setup();
        let c = cfg(false);
        sim.lock().unwrap().hold_key(0x75);
        let mut steps = 0;
        for _ in 0..4 {
            let a = run_ticks(&mut k, &mut p, &c, 40).expect("a step while held");
            assert_eq!(a, PanelAction::Feed(5.0));
            k.lost(true);
            run_action(&mut p, a).unwrap();
            steps += 1;
        }
        sim.lock().unwrap().release_key();
        run_ticks(&mut k, &mut p, &c, 10);
        assert_eq!(
            run_ticks(&mut k, &mut p, &c, 40),
            None,
            "nothing after release"
        );
        let s = sim.lock().unwrap();
        assert_eq!(steps, 4);
        assert_eq!(s.feed_stops, 0, "no stop request needed");
        assert!(s.violations.is_empty(), "{:?}", s.violations);
    }

    fn setup() -> (Printer, SimHandle, PanelKeys) {
        let (mut p, sim) = sim_printer(13_000);
        let mut k = PanelKeys::new();
        // Idle seen once: the gate is armed.
        run_ticks(&mut k, &mut p, &cfg(false), 5);
        (p, sim, k)
    }

    #[test]
    fn down_tapped_feeds_one_step_and_held_feeds_until_released() {
        let (mut p, sim, mut k) = setup();
        let c = cfg(false);
        sim.lock().unwrap().press_key(0x75);
        assert_eq!(
            run_ticks(&mut k, &mut p, &c, 10),
            Some(PanelAction::Feed(5.0))
        );
        k.lost(true);
        run_ticks(&mut k, &mut p, &c, 10);
        sim.lock().unwrap().hold_key(0x75);
        let a = film_hold(run_ticks(&mut k, &mut p, &c, 20).unwrap());
        k.lost(true);
        let t = sim.lock().unwrap().t;
        sim.lock().unwrap().key_release_at = Some(t + 800);
        run_action(&mut p, a).unwrap();
        let s = sim.lock().unwrap();
        assert_eq!(s.feed_stops, 1, "stopped on release");
        let mm = s.film_steps as f64 / opendtf_protocol::motion::Y_STEPS_PER_MM;
        assert!(mm > 3.0 && mm < 60.0, "{mm}");
        assert!(s.violations.is_empty(), "{:?}", s.violations);
    }

    /// The printer's own behavior (and Colorbox's): film keeps feeding for
    /// as long as ↓ is held, however long, and stops on release.
    #[test]
    fn down_held_for_30_s_feeds_the_whole_time_and_stops_on_release() {
        let (mut p, sim, mut k) = setup();
        let c = cfg(false);
        sim.lock().unwrap().hold_key(0x75);
        let a = film_hold(run_ticks(&mut k, &mut p, &c, 20).unwrap());
        k.lost(true);
        let t = sim.lock().unwrap().t;
        let release = t + 30_000;
        sim.lock().unwrap().key_release_at = Some(release);
        run_action(&mut p, a).unwrap();
        let s = sim.lock().unwrap();
        let mm = s.film_steps as f64 / opendtf_protocol::motion::Y_STEPS_PER_MM;
        // ≈ 28 mm/s for 30 s, in bounded segments one after the other.
        assert!(mm > 600.0, "fed the whole time: {mm}");
        assert_eq!(s.feeds.len(), 1, "one smooth program");
        assert_eq!(s.feed_stops, 1, "one stop, at the release");
        // Release seen within a poll, then the ≈ 0.22 s stop.
        assert!(
            s.t - release < 800,
            "stopped {} ms after release",
            s.t - release
        );
        assert!(s.violations.is_empty(), "{:?}", s.violations);
    }

    /// A release that shows for one read only (the key pressed again right
    /// after) still stops the film.
    #[test]
    fn a_brief_release_still_stops_the_film() {
        let (mut p, sim, mut k) = setup();
        let c = cfg(false);
        sim.lock().unwrap().hold_key(0x75);
        let a = film_hold(run_ticks(&mut k, &mut p, &c, 20).unwrap());
        k.lost(true);
        let t = sim.lock().unwrap().t;
        let release = t + 2_000;
        {
            let mut s = sim.lock().unwrap();
            s.key_release_at = Some(release);
            s.press_at = Some((release + 70, 0x75));
        }
        run_action(&mut p, a).unwrap();
        let s = sim.lock().unwrap();
        assert_eq!(s.feed_stops, 1);
        assert!(
            s.t - release < 800,
            "stopped {} ms after release",
            s.t - release
        );
        assert!(s.violations.is_empty(), "{:?}", s.violations);
    }

    /// Anything that is not a key code (not the idle 0x60 either) reads as
    /// released: the film stops at once.
    #[test]
    fn a_value_that_is_no_key_stops_the_film() {
        let (mut p, sim, mut k) = setup();
        let c = cfg(false);
        sim.lock().unwrap().hold_key(0x75);
        let a = film_hold(run_ticks(&mut k, &mut p, &c, 20).unwrap());
        k.lost(true);
        let t = sim.lock().unwrap().t;
        sim.lock().unwrap().press_at = Some((t + 1_500, 0x64));
        run_action(&mut p, a).unwrap();
        let s = sim.lock().unwrap();
        assert_eq!(s.feed_stops, 1);
        assert!(s.t - t < 2_400, "{}", s.t - t);
    }

    #[test]
    fn right_held_to_home_caps_after_the_hold() {
        let (mut p, sim, mut k) = setup();
        let c = cfg(false);
        run_action(&mut p, PanelAction::Jog(50.0)).unwrap();
        k.lost(true);
        run_ticks(&mut k, &mut p, &c, 40);
        sim.lock().unwrap().hold_key(0x72);
        let a = run_ticks(&mut k, &mut p, &c, 20).unwrap();
        assert_eq!(a, PanelAction::Hold(crate::print::HoldMove::CarriageHome));
        k.lost(true);
        // Released 0.2 s after it reaches home: the cap waits for no key.
        let t = sim.lock().unwrap().t;
        sim.lock().unwrap().key_release_at = Some(t + 2_000);
        run_action(&mut p, a).unwrap();
        let s = sim.lock().unwrap();
        assert!(s.violations.is_empty(), "{:?}", s.violations);
        assert!(s.x.abs() <= 60.0, "{}", s.x);
    }

    #[test]
    fn a_tap_then_a_hold_is_one_step_then_one_fluid_move_never_repeated_steps() {
        let (mut p, sim, mut k) = setup();
        let c = cfg(false);
        // A tap: one jog.
        sim.lock().unwrap().press_key(0x79);
        let a = run_ticks(&mut k, &mut p, &c, 10).unwrap();
        assert_eq!(a, PanelAction::Jog(50.0));
        k.lost(true);
        // Pressed again and held while that step runs (no idle seen between).
        sim.lock().unwrap().hold_key(0x79);
        run_action(&mut p, a).unwrap();
        let x1 = sim.lock().unwrap().x;
        // Still held after the step: one fluid hold, not another jog.
        let a = run_ticks(&mut k, &mut p, &c, 20).unwrap();
        assert_eq!(a, PanelAction::Hold(crate::print::HoldMove::CarriageAway));
        k.lost(true);
        let t = sim.lock().unwrap().t;
        sim.lock().unwrap().key_release_at = Some(t + 1_000);
        run_action(&mut p, a).unwrap();
        let s = sim.lock().unwrap();
        assert_eq!(s.x_stops, 1, "one fluid move, stopped on release");
        assert!(s.x > x1 + 200.0, "moved fluidly: {} -> {}", x1, s.x);
        assert!(s.violations.is_empty(), "{:?}", s.violations);
        drop(s);
        // Released: nothing more happens.
        assert_eq!(run_ticks(&mut k, &mut p, &c, 20), None, "no steps after");
    }

    #[test]
    fn a_film_tap_then_a_hold_is_one_feed_then_one_fluid_feed() {
        let (mut p, sim, mut k) = setup();
        let c = cfg(false);
        sim.lock().unwrap().press_key(0x75);
        let a = run_ticks(&mut k, &mut p, &c, 10).unwrap();
        assert_eq!(a, PanelAction::Feed(5.0));
        k.lost(true);
        sim.lock().unwrap().hold_key(0x75);
        run_action(&mut p, a).unwrap();
        let a = film_hold(run_ticks(&mut k, &mut p, &c, 20).unwrap());
        k.lost(true);
        let t = sim.lock().unwrap().t;
        sim.lock().unwrap().key_release_at = Some(t + 800);
        run_action(&mut p, a).unwrap();
        assert!(sim.lock().unwrap().violations.is_empty());
        assert_eq!(run_ticks(&mut k, &mut p, &c, 20), None, "no steps after");
    }

    #[test]
    fn a_quick_double_tap_is_two_discrete_steps() {
        let (mut p, sim, mut k) = setup();
        let c = cfg(false);
        for _ in 0..2 {
            // Released between the taps: the panel sees it idle first.
            run_ticks(&mut k, &mut p, &c, 3);
            sim.lock().unwrap().press_key(0x79);
            let a = run_ticks(&mut k, &mut p, &c, 10).unwrap();
            assert_eq!(a, PanelAction::Jog(50.0));
            k.lost(true);
            run_action(&mut p, a).unwrap();
        }
        let x = sim.lock().unwrap().x;
        assert!((2_800.0..2_900.0).contains(&x), "two 50 mm steps: {x}");
        assert_eq!(run_ticks(&mut k, &mut p, &c, 20), None);
    }

    #[test]
    fn a_left_tap_jogs_once_and_a_held_left_is_one_fluid_move_that_stops_on_release() {
        let (mut p, sim, mut k) = setup();
        let c = cfg(false);
        // One press (released before the next poll): exactly one jog.
        sim.lock().unwrap().press_key(0x79);
        let a = run_ticks(&mut k, &mut p, &c, 10).unwrap();
        assert_eq!(a, PanelAction::Jog(50.0));
        assert!(
            sim.lock()
                .unwrap()
                .panel
                .last()
                .unwrap()
                .starts_with("Move X")
        );
        k.lost(true);
        run_action(&mut p, a).unwrap();
        assert_eq!(run_ticks(&mut k, &mut p, &c, 20), None, "no repeat");
        let x1 = sim.lock().unwrap().x;
        assert!((1_400.0..1_450.0).contains(&x1), "{x1}");
        // The ready screen now offers Home.
        assert!(sim.lock().unwrap().panel.last().unwrap().contains("Ready"));
        // LEFT held: one fluid hold, run by the worker until the key is
        // released; released mid-move, the carriage stops between.
        sim.lock().unwrap().hold_key(0x79);
        let a = run_ticks(&mut k, &mut p, &c, 20).unwrap();
        assert_eq!(a, PanelAction::Hold(crate::print::HoldMove::CarriageAway));
        k.lost(true);
        let t = sim.lock().unwrap().t;
        sim.lock().unwrap().key_release_at = Some(t + 1_200);
        run_action(&mut p, a).unwrap();
        let x2 = sim.lock().unwrap().x;
        assert!(x2 > x1 + 200.0 && x2 < 12_900.0, "stopped between: {x2}");
        assert_eq!(sim.lock().unwrap().x_stops, 1, "stopped on release");
        // Held again, never released: runs to the far limit, never past it.
        {
            let mut g = sim.lock().unwrap();
            g.key_release_at = None;
            g.release_key();
        }
        run_ticks(&mut k, &mut p, &c, 10);
        sim.lock().unwrap().hold_key(0x79);
        let a = run_ticks(&mut k, &mut p, &c, 20).unwrap();
        k.lost(true);
        run_action(&mut p, a).unwrap();
        sim.lock().unwrap().release_key();
        let s = sim.lock().unwrap();
        assert!(s.x_max <= 13_000.0, "x_max {}", s.x_max);
        assert!((12_980.0..=13_000.0).contains(&s.x), "{}", s.x);
        assert!(s.violations.is_empty(), "{:?}", s.violations);
        drop(s);
        // At the limit: LEFT shows a note and moves nothing.
        run_ticks(&mut k, &mut p, &c, 10);
        sim.lock().unwrap().press_key(0x79);
        assert_eq!(run_ticks(&mut k, &mut p, &c, 10), None);
        assert!(
            sim.lock()
                .unwrap()
                .panel
                .last()
                .unwrap()
                .contains("At the far limit")
        );
    }

    #[test]
    fn right_and_return_bring_the_carriage_home_and_cap() {
        let (mut p, sim, mut k) = setup();
        let c = cfg(false);
        for code in [0x79, 0x79] {
            sim.lock().unwrap().press_key(code);
            let a = run_ticks(&mut k, &mut p, &c, 10).unwrap();
            k.lost(true);
            run_action(&mut p, a).unwrap();
            run_ticks(&mut k, &mut p, &c, 5);
        }
        sim.lock().unwrap().press_key(0x72);
        let a = run_ticks(&mut k, &mut p, &c, 10).unwrap();
        assert_eq!(a, PanelAction::Jog(-50.0));
        k.lost(true);
        run_action(&mut p, a).unwrap();
        run_ticks(&mut k, &mut p, &c, 5);
        assert!(sim.lock().unwrap().panel.last().unwrap().contains("Ready"));
        sim.lock().unwrap().press_key(0x7E);
        let a = run_ticks(&mut k, &mut p, &c, 10).unwrap();
        assert_eq!(a, PanelAction::HomeAndCap);
        k.lost(true);
        run_action(&mut p, a).unwrap();
        drop(p);
        sim.lock().unwrap().safe_at_rest().unwrap();
    }

    #[test]
    fn down_and_up_feed_freely_back_and_forth() {
        let (mut p, sim, mut k) = setup();
        let c = Config {
            feed_mm: 20.0,
            ..cfg(false)
        };
        sim.lock().unwrap().press_key(0x75);
        let a = run_ticks(&mut k, &mut p, &c, 10).unwrap();
        assert_eq!(a, PanelAction::Feed(20.0));
        run_action(&mut p, a).unwrap();
        // UP ×4 at 20 mm: 80 mm back after 20 forward. No cumulative limit
        // (as in Colorbox): every one runs.
        let mut results = Vec::new();
        for _ in 0..4 {
            run_ticks(&mut k, &mut p, &c, 5);
            sim.lock().unwrap().press_key(0x76);
            let a = run_ticks(&mut k, &mut p, &c, 10).unwrap();
            assert_eq!(a, PanelAction::FeedBack(20.0));
            k.lost(true);
            results.push(run_action(&mut p, a));
        }
        assert!(results.iter().all(Result::is_ok), "{results:?}");
        let s = sim.lock().unwrap();
        assert_eq!(s.reverse_feeds.len(), 4);
        assert!(s.reverse_feeds.iter().all(|&n| n <= 17_199));
        assert!(s.violations.is_empty(), "{:?}", s.violations);
        assert_eq!(s.reg(0x40A1), 0x18, "no lone direction write after");
        drop(s);
        // Forward again works as before.
        sim.lock().unwrap().press_key(0x75);
        run_ticks(&mut k, &mut p, &c, 10);
        let a = run_ticks(&mut k, &mut p, &c, 10);
        if let Some(a) = a {
            run_action(&mut p, a).unwrap();
        }
    }

    #[test]
    fn enter_opens_the_panel_menu_and_its_items_ask_first() {
        let (mut p, sim, mut k) = setup();
        let c = cfg(false);
        let press = |sim: &SimHandle, code| sim.lock().unwrap().press_key(code);
        press(&sim, 0x71);
        assert_eq!(run_ticks(&mut k, &mut p, &c, 6), None);
        assert_eq!(k.panel.screen, Screen::Menu(0));
        assert!(
            sim.lock()
                .unwrap()
                .panel
                .last()
                .unwrap()
                .starts_with(">Nozzle check")
        );
        press(&sim, 0x75);
        run_ticks(&mut k, &mut p, &c, 6);
        assert_eq!(k.panel.screen, Screen::Menu(1));
        press(&sim, 0x71);
        run_ticks(&mut k, &mut p, &c, 6);
        assert_eq!(k.panel.screen, Screen::Confirm(MenuItem::HeadClean));
        press(&sim, 0x71);
        assert_eq!(run_ticks(&mut k, &mut p, &c, 6), Some(PanelAction::Clean));
        assert!(
            sim.lock()
                .unwrap()
                .panel
                .last()
                .unwrap()
                .starts_with("Clean...")
        );
        // Nothing moved: the action is the app's to run.
        assert!(
            !sim.lock()
                .unwrap()
                .events
                .iter()
                .any(|e| e.starts_with("x "))
        );
    }

    #[test]
    fn keys_latched_while_the_device_was_away_are_ignored() {
        let (mut p, sim, mut k) = setup();
        let c = cfg(false);
        // A key pressed during maintenance (not ours): acknowledged, dropped.
        k.lost(false);
        sim.lock().unwrap().press_key(0x79);
        assert_eq!(run_ticks(&mut k, &mut p, &c, 10), None);
        assert_eq!(sim.lock().unwrap().key_acks, 1);
        // The next real press acts.
        sim.lock().unwrap().press_key(0x75);
        assert_eq!(
            run_ticks(&mut k, &mut p, &c, 10),
            Some(PanelAction::Feed(5.0))
        );
    }

    #[test]
    fn the_cut_switch_runs_the_manual_cut_only_when_enabled() {
        let (mut p, sim, mut k) = setup();
        // Off (the default): a note, nothing moves.
        p.sleep(Duration::from_secs(3));
        run_ticks(&mut k, &mut p, &cfg(false), 3);
        sim.lock().unwrap().cut_switch(true);
        assert_eq!(run_ticks(&mut k, &mut p, &cfg(false), 10), None);
        assert!(
            sim.lock()
                .unwrap()
                .panel
                .last()
                .unwrap()
                .contains("Manual cutter | is off")
        );
        sim.lock().unwrap().cut_switch(false);
        run_ticks(&mut k, &mut p, &cfg(false), 3);
        // On: one manual cut per press, held or not.
        sim.lock().unwrap().cut_switch(true);
        let a = run_ticks(&mut k, &mut p, &cfg(true), 10);
        assert_eq!(a, Some(PanelAction::ManualCut));
        k.lost(true);
        run_action(&mut p, a.unwrap()).unwrap();
        // Still held after the cut: no second cut.
        assert_eq!(run_ticks(&mut k, &mut p, &cfg(true), 100), None);
        sim.lock().unwrap().cut_switch(false);
        drop(p);
        let s = sim.lock().unwrap();
        assert_eq!(s.cutter_runs.len(), 1);
        assert!(s.feeds.is_empty() && s.reverse_feeds.is_empty(), "no feeds");
        s.safe_at_rest().unwrap();
    }

    fn run_hold_op(p: &mut Printer, a: PanelAction) -> (Result<(), String>, Vec<String>) {
        let op = match a {
            PanelAction::Hold(m) => ManualOp::PanelHold(m),
            other => panic!("not a hold: {other:?}"),
        };
        let mut log = Vec::new();
        let r = run_manual(p, op, &mut |l| log.push(l.to_string()), &JobControl::new());
        (r, log)
    }

    #[test]
    fn capped_held_left_uncaps_then_runs_one_fluid_move_and_never_taps() {
        let (mut p, sim, mut k) = setup();
        let c = cfg(false);
        run_action(&mut p, PanelAction::HomeAndCap).unwrap();
        assert!(sim.lock().unwrap().capped_now(), "capped first");
        k.lost(true);
        run_ticks(&mut k, &mut p, &c, 20);
        sim.lock().unwrap().hold_key(0x79);
        let a = run_ticks(&mut k, &mut p, &c, 20).unwrap();
        assert_eq!(a, PanelAction::Hold(crate::print::HoldMove::CarriageAway));
        k.lost(true);
        let t = sim.lock().unwrap().t;
        sim.lock().unwrap().key_release_at = Some(t + 3_000);
        let (r, log) = run_hold_op(&mut p, a);
        r.unwrap();
        assert!(
            log.iter().any(|l| l.contains("lowering the cap tray")),
            "{log:?}"
        );
        let (x, stops) = {
            let g = sim.lock().unwrap();
            (g.x, g.x_stops)
        };
        assert!(x > 2_000.0 && x < 13_000.0, "one fluid move: {x}");
        assert_eq!(stops, 1, "stopped once, on release");
        // Still held after the hold ended (released later): no tap steps.
        {
            let mut g = sim.lock().unwrap();
            g.key_release_at = None;
            g.hold_key(0x79);
        }
        assert_eq!(
            run_ticks(&mut k, &mut p, &c, 30),
            None,
            "no taps after a hold"
        );
        assert_eq!(sim.lock().unwrap().x, x, "nothing moved");
        // Released, then a fresh tap acts again.
        sim.lock().unwrap().release_key();
        run_ticks(&mut k, &mut p, &c, 5);
        sim.lock().unwrap().press_key(0x79);
        assert_eq!(
            run_ticks(&mut k, &mut p, &c, 10),
            Some(PanelAction::Jog(50.0))
        );
        assert!(sim.lock().unwrap().violations.is_empty());
    }

    #[test]
    fn right_held_home_caps_while_still_held_but_not_on_a_fresh_press() {
        // Still holding RIGHT after the carriage stops at home: capped.
        let (mut p, sim, mut k) = setup();
        let c = cfg(false);
        run_action(&mut p, PanelAction::Jog(50.0)).unwrap();
        k.lost(true);
        run_ticks(&mut k, &mut p, &c, 40);
        sim.lock().unwrap().hold_key(0x72);
        let a = run_ticks(&mut k, &mut p, &c, 20).unwrap();
        k.lost(true);
        let t = sim.lock().unwrap().t;
        // Released only 2.5 s after the start: well after it reached home.
        sim.lock().unwrap().key_release_at = Some(t + 2_500);
        let (r, log) = run_hold_op(&mut p, a);
        r.unwrap();
        {
            let g = sim.lock().unwrap();
            assert!(g.capped_now(), "capped: {log:?}");
            assert!(g.x.abs() <= 15.0, "parked at home: {}", g.x);
            assert!(g.violations.is_empty(), "{:?}", g.violations);
        }
        // Released at home, then a fresh press during the wait: no cap.
        let (mut p, sim, mut k) = setup();
        run_action(&mut p, PanelAction::Jog(50.0)).unwrap();
        k.lost(true);
        run_ticks(&mut k, &mut p, &c, 40);
        sim.lock().unwrap().hold_key(0x72);
        let a = run_ticks(&mut k, &mut p, &c, 20).unwrap();
        k.lost(true);
        let t = sim.lock().unwrap().t;
        sim.lock().unwrap().key_release_at = Some(t + 1_000);
        // The worker sees the release, then a new DOWN press 0.5 s later.
        let fresh = t + 2_200;
        let sim2 = sim.clone();
        let op = match a {
            PanelAction::Hold(m) => ManualOp::PanelHold(m),
            _ => unreachable!(),
        };
        let mut log = Vec::new();
        let mut pressed = false;
        run_manual(
            &mut p,
            op,
            &mut |l| {
                log.push(l.to_string());
                if !pressed && l.contains("the head is uncapped") {
                    pressed = true;
                    let mut g = sim2.lock().unwrap();
                    g.key_release_at = None;
                    g.press_at = Some((fresh, 0x75));
                }
            },
            &JobControl::new(),
        )
        .unwrap();
        let g = sim.lock().unwrap();
        assert!(
            log.iter().any(|l| l.contains("not capping")),
            "a fresh press stops the auto-cap: {log:?}"
        );
        assert!(!g.capped_now());
    }
}
