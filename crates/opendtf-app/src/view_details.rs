//! Printer Details… (board 43, layout B): one sheet shape for every printer.
//! A compact header (name, status badge and Change…, the state once on the
//! right with a warning line under it, then ink and connection on one line
//! and an Alpha note), tabs that differ by printer kind, a body of fixed
//! height (longer tabs scroll inside it, so switching tabs never resizes
//! the sheet) and a fixed footer.

use rune::tok::type_;
use rune::{El, ScrollSpec, col, el, row, text};
use rune_kit::{Dialog, Kit, SegmentedControl};

use crate::State;
use crate::escp_ui::Ink;
use crate::view::{c, muted, txt};
use crate::view_kit::CAPTION;

/// The sheet's width.
pub const SHEET_W: f32 = 560.0;

/// Which printer kind a sheet is for (each remembers its last tab).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Epson = 0,
    M1630 = 1,
    Computer = 2,
}

impl Kind {
    /// The tab each kind opens on first: Page & color for an Epson or a
    /// computer printer, General for the M1630.
    pub const OPENS_ON: [usize; 3] = [1, 0, 0];
}

impl State {
    /// The tab this kind's sheet shows (the last one picked this session).
    pub fn details_tab(&self, kind: Kind, tabs: usize) -> usize {
        self.details_tabs[kind as usize].min(tabs.saturating_sub(1))
    }

    pub fn set_details_tab(&mut self, kind: Kind, i: usize) {
        self.details_tabs[kind as usize] = i;
    }
}

/// The header's contents.
pub struct Head {
    pub name: String,
    /// ALPHA / STABLE.
    pub badge: Option<El>,
    pub change: Option<El>,
    pub state: String,
    pub state_color: rune::Color,
    /// A warning's line under the header (Out of paper, Ink low…).
    pub warn: Option<String>,
    /// Ink and connection, on one line.
    pub line: Vec<El>,
    /// The Alpha note (or the profile's line).
    pub note: Option<String>,
}

/// Small ink bars, C M Y K.
pub fn ink_bars(inks: &[Ink]) -> El {
    let color = |ch: char| {
        c(match ch {
            'C' => 0x3fb8e8,
            'M' => 0xe0479e,
            'Y' => 0xe8d23f,
            _ => 0xcfd3da,
        })
    };
    row().gap(2.0).children(inks.iter().map(|i| {
        let h = 12.0 * (i.pct as f32 / 100.0).clamp(0.0, 1.0);
        col()
            .size(4.0, 12.0)
            .radius(1.0)
            .fill(c(0x3a404c))
            .justify_end()
            .child(el().w(4.0).h(h).fill(color(i.color)))
    }))
}

/// "C 86 % · M 86 % · Y 86 % · K 72 %".
pub fn ink_text(inks: &[Ink]) -> String {
    inks.iter()
        .map(|i| format!("{} {} %", i.color, i.pct))
        .collect::<Vec<_>>()
        .join(" · ")
}

/// The header line: ink bars and levels (when reported), then the parts
/// (connection, how it started…), joined with " · ".
pub fn head_line(inks: &[Ink], parts: &[String]) -> Vec<El> {
    let mut words: Vec<String> = Vec::new();
    if !inks.is_empty() {
        words.push(ink_text(inks));
    }
    words.extend(parts.iter().cloned());
    let mut out = Vec::new();
    if !inks.is_empty() {
        out.push(ink_bars(inks));
    }
    out.push(
        text(words.join(" · "))
            .key("details-line")
            .font(type_::LABEL)
            .color(c(0xc9cdd4))
            .max_lines(1),
    );
    out
}

/// A muted line inside a tab (the LATER items, notes).
pub fn muted_line(key: &'static str, t: &str) -> El {
    text(t.to_string())
        .key(key)
        .font(CAPTION)
        .color(muted())
        .px(4.0)
        .w_full()
        .wrap()
}

/// The sheet.
#[allow(clippy::too_many_arguments)]
pub fn sheet(
    k: &Kit,
    layer: &mut Vec<El>,
    key: &'static str,
    head: Head,
    tabs: &[&str],
    cur: usize,
    pick: impl Fn(&mut State, usize) + Clone + 'static,
    body: El,
    body_h: f32,
    footer: El,
    close: impl Fn(&mut State) + Clone + 'static,
) {
    let title = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(
            text(head.name.clone())
                .key("details-name")
                .font(type_::TITLE)
                .color(txt())
                .max_lines(1)
                .shrink()
                .min_w(0.0),
        )
        .children(head.badge)
        .children(head.change)
        .child(el().grow(1.0))
        .child(el().size(8.0, 8.0).radius(4.0).fill(head.state_color))
        .child(
            text(head.state.clone())
                .key("details-state")
                .font(type_::LABEL)
                .color(head.state_color),
        );
    let header = col()
        .key("details-header")
        .w_full()
        .gap(6.0)
        .child(title)
        .children(head.warn.map(|w| {
            text(w)
                .key("details-warning")
                .role("alert")
                .font(CAPTION)
                .color(head.state_color)
                .w_full()
                .wrap()
        }))
        .child(row().w_full().gap(8.0).center_y().children(head.line))
        .children(
            head.note
                .map(|n| text(n).font(CAPTION).color(muted()).w_full().wrap()),
        );
    let tabs_el = (tabs.len() > 1).then(|| {
        SegmentedControl::new(tabs, Some(cur))
            .on_pick(move |s: &mut State, i, _| pick(s, i))
            .width(Some(SHEET_W - 40.0))
            .build(k)
            .key("details-tabs")
    });
    let body = col()
        .key("details-body")
        .w_full()
        .h(body_h)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .gap(10.0)
        .child(body);
    let close2 = close.clone();
    Dialog::new(key, head.name)
        .header(false)
        .width(SHEET_W)
        .fit()
        .body_padded(true)
        .body_scrollable(false)
        .open(true)
        .on_close(move |s: &mut State| close2(s))
        .child(
            col()
                .w_full()
                .gap(12.0)
                .child(header)
                .children(tabs_el)
                .child(body),
        )
        .footer(footer)
        .build(k, layer);
}
