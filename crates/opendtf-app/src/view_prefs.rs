//! The Settings window (⌘,): a sidebar of pages grouped by what you're doing
//! (App, Sheets & jobs, Printer, Business) with a search, and one page of
//! setting cards at a time. Every change applies and saves at once
//! (`State::set_prefs`); new-sheet defaults apply to the next new sheet
//! (File → New) and the next launch.

use rune::tok::type_;
use rune::{Cursor, El, Key, Tx, col, el, icon, row, text};
use rune_kit::{
    Button, ButtonVariant, ControlSize, Dialog, Kit, Link as LinkButton, NumberField,
    SegmentedControl, Select, SelectAppearance, Switch, TextInput,
};

use crate::State;
use crate::device::{self, Link};
use crate::media::{self, MediaKind, ROLL_WIDTHS, SHEETS};
use crate::prefs::{
    self, AUTOSAVE_CHOICES, F_GAP, F_GRID, F_GRID_DIV, F_MARGIN, F_ROLL_W, F_SHEET_H, F_SHEET_W,
    Page,
};
use crate::theme::Theme;
use crate::view::{c, muted, txt};
use crate::view_kit::{BODY, CAPTION, GROUP};

/// The window (clamped to the app window by the dialog).
const WIN_W: f32 = 1100.0;
const WIN_H: f32 = 780.0;
const SIDEBAR_W: f32 = 240.0;
/// A select's popup width inside a card row.
const SELECT_W: f32 = 260.0;

// Palette tokens (dark values; `c` maps them for the light theme).
fn panel() -> rune::Color {
    c(0x17191e)
}
fn well() -> rune::Color {
    c(0x121419)
}
fn card_fill() -> rune::Color {
    c(0x1d2027)
}
fn line() -> rune::Color {
    c(0x262a33)
}
fn amber() -> rune::Color {
    c(0xe5b94e)
}
fn green() -> rune::Color {
    c(0x4cc38a)
}
fn accent() -> rune::Color {
    c(0x4c8dff)
}
fn error_text() -> rune::Color {
    c(0xffb3a8)
}

pub fn dialog(s: &State, k: &Kit, layer: &mut Vec<El>) {
    if !s.prefs.open {
        return;
    }
    let pages = prefs::pages_for(&s.prefs.query.text, s.printer_tools());
    // A search that hides the open page shows its first match instead.
    let page = if pages.contains(&s.prefs.page) || pages.is_empty() {
        s.prefs.page
    } else {
        pages[0]
    };
    let body = row()
        .w_full()
        .h(WIN_H - 56.0)
        .child(sidebar(s, k, &pages, page))
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .h_full()
                .child(page_header(page))
                .child(
                    col()
                        .w_full()
                        .grow(1.0)
                        .min_h(0.0)
                        .scroll(rune::ScrollSpec {
                            stick_bottom: false,
                        })
                        .child(col().w_full().px(32.0).py(20.0).gap(18.0).children(
                            if pages.is_empty() {
                                vec![
                                    text("No settings match your search.".to_string())
                                        .font(BODY)
                                        .color(muted()),
                                ]
                            } else {
                                page_body(s, k, layer, page)
                            },
                        )),
                ),
        );
    let (dot, status) = crate::view::link_chip(s);
    let printer_status = s.printer_tools().then(|| {
        row()
            .gap(8.0)
            .center_y()
            .child(el().size(8.0, 8.0).radius(4.0).fill(c(dot)))
            .child(text(status).font(CAPTION).color(muted()).max_lines(1))
    });
    let footer = row()
        .w_full()
        .px(20.0)
        .py(12.0)
        .gap(16.0)
        .center_y()
        .child(
            text("Changes apply and save at once.".to_string())
                .font(CAPTION)
                .color(muted())
                .grow(1.0)
                .shrink()
                .min_w(0.0),
        )
        .children(printer_status)
        .child(
            Button::new("Done")
                .variant(ButtonVariant::Contrast)
                .on_press(|s: &mut State| s.close_prefs())
                .build(k)
                .key("prefs-done"),
        );
    Dialog::new(
        "prefs",
        if cfg!(target_os = "macos") {
            "Settings"
        } else {
            "Preferences"
        },
    )
    .width(WIN_W)
    .height(WIN_H)
    .header(false)
    .body_padded(false)
    .body_scrollable(false)
    .open(true)
    .on_close(|s: &mut State| s.close_prefs())
    .child(body)
    .footer(footer)
    .build(k, layer);
}

// ── sidebar ───────────────────────────────────────────────────────────

fn sidebar(s: &State, k: &Kit, pages: &[Page], page: Page) -> El {
    let search = TextInput::new(&s.prefs.query)
        .placeholder("Search settings")
        .label("Search settings")
        .on_edit(|s: &mut State| &mut s.prefs.query)
        .on_change(|s: &mut State, _: &mut Tx| s.prefs_query_changed())
        .on_key(
            |s: &mut State, ev: &rune::KeyEvent, _: &mut Tx| match ev.key {
                Key::Down => {
                    s.prefs_step(1);
                    true
                }
                Key::Up => {
                    s.prefs_step(-1);
                    true
                }
                Key::Escape if !s.prefs.query.text.is_empty() => {
                    s.prefs.query = rune::TextEdit::new("");
                    true
                }
                _ => false,
            },
        )
        .width(None)
        .build(k)
        .w_full()
        .key("prefs-search");
    let mut list = col()
        .w(SIDEBAR_W)
        .h_full()
        .fill(panel())
        .border_sides([0.0, 1.0, 0.0, 0.0], line())
        .px(12.0)
        .py(18.0)
        .gap(16.0)
        .child(
            text(
                if cfg!(target_os = "macos") {
                    "Settings"
                } else {
                    "Preferences"
                }
                .to_string(),
            )
            .font(type_::TITLE)
            .color(txt())
            .px(8.0),
        )
        .child(search);
    for group in Page::GROUPS {
        let items: Vec<Page> = pages
            .iter()
            .copied()
            .filter(|p| p.group() == group)
            .collect();
        if items.is_empty() {
            continue;
        }
        let mut g = col().w_full().gap(2.0).child(
            text(group.to_uppercase())
                .font(GROUP)
                .color(muted())
                .px(10.0)
                .pb(4.0),
        );
        for p in items {
            let on = p == page;
            g = g.child(
                row()
                    .key(format!("prefs-page-{}", page_key(p)))
                    .role("tab")
                    .label(p.title().to_string())
                    .focusable(true)
                    .w_full()
                    .px(10.0)
                    .py(7.0)
                    .radius(7.0)
                    .fill(if on {
                        c(0x23304a)
                    } else {
                        c(0x17191e).alpha(0.0)
                    })
                    .hover(if on { c(0x283754) } else { c(0x23272f) })
                    .cursor(Cursor::Pointer)
                    .child(text(p.title().to_string()).font(BODY).color(if on {
                        txt()
                    } else {
                        muted()
                    }))
                    .on_press(move |s: &mut State| s.prefs_open_page(p))
                    .on_key_preview(|s: &mut State, ev: &rune::KeyEvent, tx: &mut Tx| {
                        let d = match ev.key {
                            Key::Down => 1,
                            Key::Up => -1,
                            _ => return false,
                        };
                        s.prefs_step(d);
                        tx.focus(format!("prefs-page-{}", page_key(s.prefs.page)), false);
                        true
                    }),
            );
        }
        list = list.child(g);
    }
    if !s.printer_tools() {
        list = list.child(
            col()
                .key("prefs-printer-hidden")
                .w_full()
                .px(10.0)
                .gap(6.0)
                .child(text("PRINTER".to_string()).font(GROUP).color(muted()))
                .child(
                    text(
                        "The Printer section, Print defaults and the Hot folder are hidden \
                         while printer tools are off."
                            .to_string(),
                    )
                    .font(CAPTION)
                    .color(muted())
                    .w_full()
                    .wrap(),
                )
                .child(
                    LinkButton::new("Printer tools…")
                        .on_press(|s: &mut State| s.prefs_open_page(Page::PrinterTools))
                        .build(k)
                        .key("prefs-printer-hidden-link"),
                ),
        );
    }
    list
}

/// A stable key fragment for a page.
pub(crate) fn page_key(p: Page) -> &'static str {
    match p {
        Page::General => "general",
        Page::Appearance => "appearance",
        Page::PrinterTools => "printer-tools",
        Page::Updates => "updates",
        Page::Media => "media",
        Page::ShirtSizes => "shirt-sizes",
        Page::PrintDefaults => "print-defaults",
        Page::HotFolder => "hot-folder",
        Page::Connection => "connection",
        Page::Calibration => "calibration",
        Page::Maintenance => "maintenance",
        Page::Schedule => "schedule",
        Page::InkWaste => "ink-waste",
        Page::Panel => "panel",
        Page::Costs => "costs",
        Page::Pricing => "pricing",
    }
}

fn page_header(p: Page) -> El {
    col()
        .w_full()
        .px(32.0)
        .pt(24.0)
        .pb(16.0)
        .gap(4.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], line())
        .child(text(p.group().to_string()).font(CAPTION).color(muted()))
        .child(
            text(p.title().to_string())
                .font(type_::TITLE)
                .color(txt())
                .key("prefs-title"),
        )
        .child(
            text(p.description().to_string())
                .font(BODY)
                .color(muted())
                .w_full()
                .wrap(),
        )
}

fn page_body(s: &State, k: &Kit, layer: &mut Vec<El>, p: Page) -> Vec<El> {
    match p {
        Page::General => general(s, k, layer),
        Page::Appearance => appearance(s, k),
        Page::PrinterTools => crate::view_printer_tools::page(s, k),
        Page::Updates => crate::view_update::page(s, k),
        Page::Media => media_page(s, k, layer),
        Page::ShirtSizes => crate::view_shirt::page(s, k),
        Page::PrintDefaults => print_defaults(s, k),
        Page::HotFolder => hot_folder(s, k),
        Page::Connection => connection(s, k, layer),
        Page::Calibration => calibration(s, k),
        Page::Maintenance => maintenance(s, k),
        Page::Schedule => schedule(s, k, layer),
        Page::InkWaste => ink_waste(s, k),
        Page::Panel => panel_page(s, k),
        Page::Costs => costs(s, k),
        Page::Pricing => crate::view_pricing::page(s, k),
    }
}

// ── building blocks ───────────────────────────────────────────────────

/// A card: an optional title bar, then rows split by hairlines.
pub(crate) fn card(title: Option<El>, rows: Vec<El>) -> El {
    let mut c_ = col()
        .w_full()
        .fill(card_fill())
        .border(1.0, line())
        .radius(10.0)
        .clip_rounded(10.0);
    let titled = title.is_some();
    if let Some(t) = title {
        c_ = c_.child(row().w_full().px(18.0).py(12.0).center_y().child(t));
    }
    for (i, r) in rows.into_iter().enumerate() {
        if i > 0 || titled {
            c_ = c_.child(el().w_full().h(1.0).fill(line()));
        }
        c_ = c_.child(r);
    }
    c_
}

pub(crate) fn card_title(t: &str) -> El {
    text(t.to_string())
        .font(type_::LABEL)
        .color(txt())
        .grow(1.0)
}

/// A setting row: the name and a short help line on the left, the control
/// on the right.
pub(crate) fn setting(name: &str, help: &str, control: El) -> El {
    row()
        .w_full()
        .px(18.0)
        .py(12.0)
        .gap(20.0)
        .center_y()
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(3.0)
                .child(text(name.to_string()).font(BODY).color(txt()))
                .children((!help.is_empty()).then(|| {
                    text(help.to_string())
                        .font(CAPTION)
                        .color(muted())
                        .w_full()
                        .wrap()
                })),
        )
        .child(control)
}

/// A muted paragraph inside a card.
pub(crate) fn card_note(t: impl Into<String>) -> El {
    row()
        .w_full()
        .px(18.0)
        .py(12.0)
        .child(text(t.into()).font(CAPTION).color(muted()).w_full().wrap())
}

fn value_text(t: impl Into<String>) -> El {
    text(t.into()).font(crate::view_kit::NUM).color(txt())
}

pub(crate) fn switch(
    k: &Kit,
    key: &str,
    name: &str,
    on: bool,
    f: impl Fn(&mut State) + 'static,
) -> El {
    Switch::new(on)
        .label(name.to_string())
        .hide_label()
        .on_toggle(f)
        .build(k)
        .key(key.to_string())
}

pub(crate) fn ghost(k: &Kit, title: &str, key: &str, f: impl Fn(&mut State) + 'static) -> El {
    Button::new(title.to_string())
        .variant(ButtonVariant::Ghost)
        .on_press(f)
        .build(k)
        .key(key.to_string())
}

/// A pill badge.
fn badge(t: &str, fg: rune::Color) -> El {
    row()
        .px(8.0)
        .py(2.0)
        .radius(999.0)
        .fill(c(0x23272f))
        .child(text(t.to_string()).font(CAPTION).color(fg))
}

fn field(s: &State, k: &Kit, i: usize, name: &'static str, suffix: &str, mm: bool) -> El {
    let inch = s.inch && mm;
    NumberField::new(&s.prefs.fields[i])
        .label(name)
        .suffix(suffix.to_string())
        .range(0.0..=100_000.0)
        .step(if inch { 0.1 } else { 1.0 })
        .decimals(if inch { 2 } else { 0 })
        .on_edit(move |s: &mut State| &mut s.prefs.fields[i])
        .on_commit(move |s: &mut State, v| s.commit_prefs_field(i, v))
        .build(k)
        .key(format!("prefs-field-{i}"))
        .w(140.0)
}

pub(crate) fn toggle_select(s: &mut State, key: &'static str) {
    s.prefs.select = if s.prefs.select == Some(key) {
        None
    } else {
        Some(key)
    };
}

/// A folder with the home folder shown as `~` (shorter, and no user name).
fn short_home(d: &std::path::Path) -> String {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    match home.map(std::path::PathBuf::from) {
        Some(h) if d.starts_with(&h) => {
            let rest = d.strip_prefix(&h).unwrap_or(d);
            let sep = std::path::MAIN_SEPARATOR;
            format!("~{sep}{}", rest.display())
        }
        _ => d.display().to_string(),
    }
}

// ── App ───────────────────────────────────────────────────────────────

fn general(s: &State, k: &Kit, layer: &mut Vec<El>) -> Vec<El> {
    let p = &s.prefs.prefs;
    let names: Vec<&str> = AUTOSAVE_CHOICES.iter().map(|a| a.1).collect();
    let cur = AUTOSAVE_CHOICES
        .iter()
        .find(|a| a.0 == p.autosave_secs)
        .map_or("Every 2 minutes", |a| a.1);
    let units = SegmentedControl::new(&["Inches", "Millimeters"], Some((!p.inch) as usize))
        .on_pick(|s: &mut State, i, _| {
            s.set_prefs(|p| p.inch = i == 0);
            // Units are a display choice: switch now, not only on New.
            s.set_inch(i == 0);
            s.sync_prefs_fields();
        })
        .fit()
        .build(k);
    let autosave = Select::new("prefs-autosave", &names)
        .label("Autosave")
        .appearance(SelectAppearance::Field)
        .width(SELECT_W)
        .current(Some(cur))
        .open(s.prefs.select == Some("prefs-autosave"))
        .on_toggle(|s: &mut State| toggle_select(s, "prefs-autosave"))
        .on_close(|s: &mut State| s.prefs.select = None)
        .on_choose(|s: &mut State, v: &str, _| {
            s.prefs.select = None;
            if let Some(a) = AUTOSAVE_CHOICES.iter().find(|a| a.1 == v) {
                s.set_prefs(|p| p.autosave_secs = a.0);
            }
        })
        .build(k, layer);
    vec![
        card(
            Some(card_title("Workspace")),
            vec![
                setting(
                    "Open the last project on launch",
                    "Pick up where you left off.",
                    switch(
                        k,
                        "prefs-open-last",
                        "Open the last project on launch",
                        p.open_last,
                        |s: &mut State| s.set_prefs(|p| p.open_last = !p.open_last),
                    ),
                ),
                setting(
                    "Show rulers",
                    "Rulers along the top and left of the sheet.",
                    switch(
                        k,
                        "prefs-rulers",
                        "Show rulers",
                        p.rulers,
                        |s: &mut State| {
                            let on = !s.prefs.prefs.rulers;
                            s.set_prefs(|p| p.rulers = on);
                            s.rulers = on;
                        },
                    ),
                ),
                setting("Units", "Rulers, sizes and positions.", units),
            ],
        ),
        card(
            Some(card_title("Grid")),
            vec![
                setting(
                    "Grid spacing",
                    "A grid line every this far (View › Show grid, ⌘'). Items snap to it \
                     with View › Snap to › Grid.",
                    field(s, k, F_GRID, "Grid spacing", s.unit(), true),
                ),
                setting(
                    "Subdivisions",
                    "Finer lines between grid lines, shown when zoomed in.",
                    field(s, k, F_GRID_DIV, "Subdivisions", "", false),
                ),
            ],
        ),
        card(
            Some(card_title("Saving")),
            vec![setting(
                "Autosave for crash recovery",
                "Keeps a recovery copy of unsaved work and offers it after a crash. It never \
                 overwrites your project.",
                autosave,
            )],
        ),
    ]
}

fn appearance(s: &State, k: &Kit) -> Vec<El> {
    let names: Vec<&str> = Theme::ALL.iter().map(|t| t.name()).collect();
    let cur = Theme::ALL.iter().position(|t| *t == s.prefs.prefs.theme);
    let theme = SegmentedControl::new(&names, cur)
        .on_pick(|s: &mut State, i, tx| {
            let t = Theme::ALL[i.min(2)];
            s.set_prefs(|p| p.theme = t);
            // Native chrome (title bar, menus, file dialogs) follows.
            tx.set_color_scheme(t.scheme());
        })
        .fit()
        .build(k);
    vec![card(
        None,
        vec![
            setting(
                "Theme",
                "System follows your computer's light or dark appearance.",
                theme,
            ),
            card_note(
                "The canvas around the sheet stays neutral gray in either theme, so artwork \
                 colors read the same.",
            ),
        ],
    )]
}

// ── Sheets & jobs ─────────────────────────────────────────────────────

fn media_page(s: &State, k: &Kit, layer: &mut Vec<El>) -> Vec<El> {
    let p = &s.prefs.prefs;
    let m = p.media;
    let unit = s.unit();
    let kind = SegmentedControl::new(
        &["Roll", "Sheet"],
        Some((m.kind == MediaKind::Sheet) as usize),
    )
    .on_pick(|s: &mut State, i, _| {
        s.set_prefs(|p| {
            p.media.kind = if i == 1 {
                MediaKind::Sheet
            } else {
                MediaKind::Roll
            }
        })
    })
    .fit()
    .build(k);
    let mut media_rows = vec![setting("Media", "Roll film or cut sheets.", kind)];
    match m.kind {
        MediaKind::Roll => {
            let names: Vec<&str> = ROLL_WIDTHS.iter().map(|r| r.0).collect();
            media_rows.push(setting(
                "Roll width",
                "",
                Select::new("prefs-roll", &names)
                    .label("Roll width")
                    .appearance(SelectAppearance::Field)
                    .width(SELECT_W)
                    .current(Some(ROLL_WIDTHS[m.roll_preset.min(media::CUSTOM_ROLL)].0))
                    .open(s.prefs.select == Some("prefs-media"))
                    .on_toggle(|s: &mut State| toggle_select(s, "prefs-media"))
                    .on_close(|s: &mut State| s.prefs.select = None)
                    .on_choose(|s: &mut State, v: &str, _| {
                        s.prefs.select = None;
                        if let Some(i) = ROLL_WIDTHS.iter().position(|r| r.0 == v) {
                            s.set_prefs(|p| p.media.roll_preset = i);
                        }
                    })
                    .build(k, layer),
            ));
            if m.roll_preset == media::CUSTOM_ROLL {
                media_rows.push(setting(
                    "Custom width",
                    "",
                    field(s, k, F_ROLL_W, "Width", unit, true),
                ));
            }
        }
        MediaKind::Sheet => {
            let names: Vec<&str> = SHEETS.iter().map(|r| r.0).collect();
            media_rows.push(setting(
                "Sheet size",
                "",
                Select::new("prefs-sheet", &names)
                    .label("Sheet size")
                    .appearance(SelectAppearance::Field)
                    .width(SELECT_W)
                    .current(Some(SHEETS[m.sheet_preset.min(media::CUSTOM_SHEET)].0))
                    .open(s.prefs.select == Some("prefs-media"))
                    .on_toggle(|s: &mut State| toggle_select(s, "prefs-media"))
                    .on_close(|s: &mut State| s.prefs.select = None)
                    .on_choose(|s: &mut State, v: &str, _| {
                        s.prefs.select = None;
                        if let Some(i) = SHEETS.iter().position(|r| r.0 == v) {
                            s.set_prefs(|p| p.media.sheet_preset = i);
                        }
                    })
                    .build(k, layer),
            ));
            if m.sheet_preset == media::CUSTOM_SHEET {
                media_rows.push(setting(
                    "Custom size",
                    "",
                    row()
                        .gap(8.0)
                        .child(field(s, k, F_SHEET_W, "W", unit, true))
                        .child(field(s, k, F_SHEET_H, "H", unit, true)),
                ));
            }
        }
    }
    vec![
        card(Some(card_title("Media for new sheets")), media_rows),
        card(
            Some(card_title("Layout")),
            // The start margin is in Calibration, with the carriage travel.
            vec![setting(
                "Gap",
                "Spaces new and auto-nested items.",
                field(s, k, F_GAP, "Gap", unit, true),
            )],
        ),
        apply_card(k),
    ]
}

fn apply_card(k: &Kit) -> El {
    card(
        None,
        vec![setting(
            "Apply to this sheet",
            "New sheets start with these; File → New applies them too.",
            ghost(k, "Apply to this sheet", "prefs-apply", |s: &mut State| {
                s.apply_prefs_defaults();
                s.message = Some("Defaults applied to this sheet.".into());
            }),
        )],
    )
}

fn print_defaults(s: &State, k: &Kit) -> Vec<El> {
    let speed = SegmentedControl::new(
        &["High", "Medium", "Low"],
        Some(s.prefs.prefs.print_speed as usize),
    )
    .on_pick(|s: &mut State, i, _| {
        s.set_prefs(|p| p.print_speed = opendtf_protocol::pass::PrintSpeed::ALL[i.min(2)])
    })
    .fit()
    .build(k);
    vec![
        card(
            None,
            vec![setting(
                "Print speed",
                "Slower speeds print sharper fine detail and take longer. Change it per sheet \
                 in Output.",
                speed,
            )],
        ),
        apply_card(k),
    ]
}

fn hot_folder(s: &State, k: &Kit) -> Vec<El> {
    use crate::hotfolder::{DONE, FAILED, Layout};
    let h = &s.prefs.prefs.hot_folder;
    let folder_name = h.folder.as_deref().map(short_home);
    let choose = Button::new(if h.folder.is_some() {
        "Change…"
    } else {
        "Choose…"
    })
    .variant(ButtonVariant::Neutral)
    .on_press(|s: &mut State, tx: &mut Tx| s.choose_hot_folder(tx))
    .build(k)
    .key("prefs-hot-choose");
    let layout = SegmentedControl::new(
        &["Nest onto one sheet", "One sheet per file"],
        Some((h.layout == Layout::PerFile) as usize),
    )
    .on_pick(|s: &mut State, i, _| {
        s.set_prefs(|p| {
            p.hot_folder.layout = if i == 0 {
                Layout::Nest
            } else {
                Layout::PerFile
            }
        })
    })
    .fit()
    .build(k);
    let status = match (h.on, &folder_name) {
        (true, Some(_)) => {
            "Watching. New files are added to the queue about 2 seconds after they finish saving."
        }
        (true, None) => "Choose a folder to start watching.",
        (false, _) => "Off. Nothing is watched.",
    };
    vec![
        card(
            None,
            vec![
                setting(
                    "Watch a hot folder",
                    "PNG, JPEG, TIFF, PDF, SVG and ZIP files, and OpenDTF projects, saved into the \
                     folder become new sheets in the queue.",
                    switch(
                        k,
                        "prefs-hot-on",
                        "Watch a hot folder",
                        h.on,
                        |s: &mut State| s.set_prefs(|p| p.hot_folder.on = !p.hot_folder.on),
                    ),
                ),
                setting(
                    "Folder",
                    folder_name.as_deref().unwrap_or("No folder chosen"),
                    choose,
                ),
                card_note(status),
            ],
        ),
        card(
            Some(card_title("New files")),
            vec![
                setting(
                    "Layout",
                    "Files saved together are auto-nested with your Auto-nest settings, or each \
                     gets its own sheet. Projects keep their own layout.",
                    layout,
                ),
                setting(
                    "Move processed files",
                    &format!(
                        "Into “{DONE}” when queued; files that can't be read go to “{FAILED}” \
                         with a note saying why. Off: files stay, and files already in the \
                         folder are left alone."
                    ),
                    switch(
                        k,
                        "prefs-hot-move",
                        "Move processed files",
                        h.move_done,
                        |s: &mut State| {
                            s.set_prefs(|p| p.hot_folder.move_done = !p.hot_folder.move_done)
                        },
                    ),
                ),
            ],
        ),
        card(
            None,
            vec![card_note(
                "Hot-folder sheets only join the queue. They print when you start the queue (or \
                 while it is already running), after its safety checks, with the media and print \
                 defaults of new sheets.",
            )],
        ),
    ]
}

// ── Printer ───────────────────────────────────────────────────────────

fn link_status(s: &State) -> String {
    match &s.link {
        Link::Absent => "Not connected".to_string(),
        Link::Ready => "Ready".to_string(),
        Link::NeedScript => "Needs start-up; no script saved yet".to_string(),
        Link::NeedModel => "Choose the printer model to start it".to_string(),
        Link::Starting { percent } => format!("Starting… {percent}%"),
        Link::Failed(e) => format!("Start-up failed: {e}"),
        Link::Checking => "Checking…".to_string(),
        Link::InUse => crate::device::NO_ACCESS.to_string(),
        Link::Busy => "Busy with its own routine".to_string(),
        Link::Unverified(r) => format!("Status {:02X} (unverified; {r})", r.r400f),
        Link::NotReady(r) => format!(
            "Not started: the printer didn't report that it finished its own start-up within 2 minutes ({r}). Use Start printer."
        ),
    }
}

/// A profile's status chip: STABLE green, BETA blue, ALPHA amber.
fn status_chip(st: opendtf_protocol::printers::Status) -> El {
    use opendtf_protocol::printers::Status;
    let (t, col_) = match st {
        Status::Stable => ("STABLE", c(0x5fd08a)),
        Status::Beta => ("BETA", c(0x7fb2ff)),
        Status::Alpha => ("ALPHA", amber()),
    };
    badge(t, col_)
}

/// One line under a profile's name: what its status means.
fn status_line(m: opendtf_protocol::model::PrinterModel) -> String {
    use opendtf_protocol::model::PrinterModel;
    use opendtf_protocol::printers::Status;
    let p = m.printer();
    match (m, p.status) {
        (PrinterModel::Loaded(_), _) => format!(
            "Loaded from {}. OpenDTF asks before its first move.",
            p.source.clone().unwrap_or_default()
        ),
        (_, Status::Stable) => "Tested by the OpenDTF team on the real printer.".into(),
        (_, Status::Beta) => {
            "Tried by the printer's owner, with support bundles reviewed by the OpenDTF team; not \
             tested by the team."
                .into()
        }
        (_, Status::Alpha) => format!(
            "Not yet tried on a real {}: watch the first head clean and the first print.",
            p.short_name
        ),
    }
}

/// Settings › Connection: the printer profile, its status and what it sets.
fn model_card(s: &State, k: &Kit, _layer: &mut Vec<El>) -> El {
    use opendtf_protocol::model::PrinterModel;
    let chosen = s.prefs.prefs.printer_model;
    let mut rows = vec![setting(
        "Printer profile",
        "Printers with the same board look alike over USB, so OpenDTF asks. The profile sets the \
         carriage speed and travel, the ink pump and the cutter.",
        el(),
    )];
    for m in PrinterModel::available() {
        let p = m.printer();
        let on = chosen == Some(m);
        let source = match p.source {
            None => format!("built in · {}", p.version),
            Some(_) => format!("file · {}", p.version),
        };
        let mark = el().size(16.0, 16.0).radius(8.0).border(
            if on { 5.0 } else { 1.5 },
            if on { c(0x4c8dff) } else { c(0x4a505c) },
        );
        rows.push(
            row()
                .key(format!("prefs-profile-{}", m.key()))
                .role("radio")
                .label(p.name.clone())
                .focusable(true)
                .w_full()
                .px(18.0)
                .py(10.0)
                .gap(12.0)
                .center_y()
                .fill(if on {
                    c(0x23304a)
                } else {
                    c(0x23304a).alpha(0.0)
                })
                .hover(c(0x23272f))
                .cursor(Cursor::Pointer)
                .child(mark)
                .child(
                    col()
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .gap(3.0)
                        .child(
                            row()
                                .gap(8.0)
                                .center_y()
                                .child(text(p.name.clone()).font(BODY).color(txt()))
                                .child(status_chip(p.status)),
                        )
                        .child(
                            text(status_line(m))
                                .font(CAPTION)
                                .color(muted())
                                .w_full()
                                .wrap(),
                        ),
                )
                .child(text(source).font(CAPTION).color(muted()))
                .on_press(move |s: &mut State| s.set_printer_model(m)),
        );
    }
    let m = s.printer_model();
    let (profile, _) = opendtf_protocol::profile::PrinterProfile::load();
    let travel = format!(
        "{} counts · {}",
        fmt_thousands(profile.effective_max_travel()),
        if profile.max_travel != opendtf_protocol::motion::DEFAULT_MAX_TRAVEL {
            "measured"
        } else {
            "not measured"
        }
    );
    let fact = |k_: &str, v: String| {
        col()
            .grow(1.0)
            .shrink()
            .min_w(0.0)
            .gap(3.0)
            .child(text(k_.to_string()).font(CAPTION).color(muted()))
            .child(text(v).font(BODY).color(txt()).w_full().wrap())
    };
    if chosen.is_some() {
        rows.push(
            row()
                .w_full()
                .px(18.0)
                .py(12.0)
                .gap(16.0)
                .child(fact("Carriage travel", travel))
                .child(fact("Motion", m.motion_text().to_string()))
                .child(fact("Ink pump", m.pump_text().to_string()))
                .child(fact("Cutter", m.cutter_text().to_string())),
        );
    } else {
        rows.push(card_note(
            "Not chosen yet: printing and maintenance wait until you choose.",
        ));
    }
    if s.prefs.profile_details && chosen.is_some() {
        rows.push(card_note(profile_details(m)));
    }
    if m.status() == opendtf_protocol::printers::Status::Alpha
        && chosen.is_some()
        && !matches!(m, PrinterModel::Loaded(_))
    {
        rows.push(card_note(format!(
            "Alpha profile. Not yet tried on a real {}: watch the first head clean and the first \
             print, and measure the carriage travel before printing wide.",
            m.label()
        )));
    }
    let details = if s.prefs.profile_details {
        "Hide details"
    } else {
        "Details…"
    };
    rows.push(
        row()
            .w_full()
            .px(18.0)
            .py(10.0)
            .gap(8.0)
            .center_y()
            .child(
                col()
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0)
                    .gap(2.0)
                    .child(
                        text(
                            "OpenDTF comes with no warranty (AGPL v3). Alpha and beta profiles \
                             haven't been tested by the OpenDTF team.",
                        )
                        .font(CAPTION)
                        .color(muted())
                        .w_full()
                        .wrap(),
                    )
                    .child(
                        LinkButton::new("Disclaimer")
                            .on_press(|s: &mut State, tx: &mut Tx| {
                                if tx.open_url(crate::support::DISCLAIMER_URL).is_err() {
                                    s.message = Some(format!(
                                        "Couldn't open the browser: {}",
                                        crate::support::DISCLAIMER_URL
                                    ));
                                }
                            })
                            .build(k)
                            .key("prefs-profile-disclaimer"),
                    ),
            )
            .child(
                Button::new(details)
                    .variant(ButtonVariant::Neutral)
                    .on_press(|s: &mut State| s.prefs.profile_details = !s.prefs.profile_details)
                    .build(k)
                    .key("prefs-profile-details"),
            )
            .child(
                Button::new("Load a profile file…")
                    .variant(ButtonVariant::Neutral)
                    .on_press(|s: &mut State, tx: &mut Tx| s.choose_profile_file(tx))
                    .build(k)
                    .key("prefs-profile-load"),
            ),
    );
    card(None, rows).key("prefs-model-card")
}

/// "Details…": the profile's values, read-only.
fn profile_details(m: opendtf_protocol::model::PrinterModel) -> String {
    use opendtf_protocol::printers::Flush;
    let p = m.printer();
    let pump = &p.pump;
    let flush = match pump.flush {
        Flush::SoakThenClean => format!(
            "{} ms, soak {} ms, then a head clean",
            pump.flush_pump_ms, pump.flush_soak_ms
        ),
        Flush::CappedRun => format!("one capped run, {} ms", pump.flush_pump_ms),
    };
    let motion = match p.print_move {
        Some(mv) => format!("one speed, table {} / divider {}", mv.table_len, mv.divider),
        None => "High / Medium / Low (the board's print moves)".into(),
    };
    let mut out = format!(
        "{} {} · {} · USB {:04x}:{:04x} · backend {}\nHead {} ({})\nPump bit {:#04x}: clean {} + {} + {}{} ms; \
         flush {flush}; load ink {} ms\nMotion: {motion}; overrun {} counts; settle up to {} ms\n\
         Travel until measured {} counts; print start {} mm; cutter {}",
        p.name,
        p.version,
        p.status.label(),
        p.usb.0,
        p.usb.1,
        p.backend.id,
        p.head_model,
        p.head_layout.join(" "),
        pump.bit,
        pump.clean_pulse_ms,
        pump.clean_drain_ms,
        pump.clean_mic_ms,
        if pump.clean_final_drain_ms > 0 {
            format!(" + {}", pump.clean_final_drain_ms)
        } else {
            String::new()
        },
        pump.load_ink_ms,
        p.overrun,
        p.settle_max_ms,
        fmt_thousands(p.travel_default),
        p.print_start_mm,
        if p.cutter { "on" } else { "off" },
    );
    if !p.tested_by.is_empty() {
        out.push_str(&format!("\n{}", p.tested_by));
    }
    for w in &p.warnings {
        out.push_str(&format!("\nNote: {w}"));
    }
    out
}

fn connection(s: &State, k: &Kit, layer: &mut Vec<El>) -> Vec<El> {
    if s.prefs.scene_usb_only {
        return vec![driver_card(s, k), crate::view_usb_ports::card_el(s, k)];
    }
    let p = &s.prefs.prefs;
    let last = s.device.lock().ok().and_then(|d| d.last_startup.clone());
    let script = device::script_saved();
    let (dot, _) = crate::view::link_chip(s);
    let name = s.printer_name();
    let started = if script {
        "started with your recorded start-up"
    } else {
        "started with the built-in start-up"
    };
    let status_card = row()
        .w_full()
        .fill(card_fill())
        .border(1.0, line())
        .radius(10.0)
        .padding(18.0)
        .gap(16.0)
        .center_y()
        .child(el().size(12.0, 12.0).radius(6.0).fill(c(dot)))
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(3.0)
                .child(text(name).font(type_::LABEL).color(txt()))
                .child(
                    text(if s.link == Link::Ready {
                        format!("Ready · {started}")
                    } else {
                        link_status(s)
                    })
                    .font(CAPTION)
                    .color(muted())
                    .w_full()
                    .wrap(),
                ),
        );
    let mut out = vec![
        status_card,
        model_card(s, k, layer),
        card(
            Some(card_title("Start-up")),
            vec![
                setting(
                    "Start-up script",
                    "OpenDTF starts the printer with its own generated start-up. A \
                     startup-script.bin in the settings folder overrides it; delete the file to \
                     go back to the built-in one.",
                    value_text(if script { "Recorded" } else { "Built in" }),
                ),
                setting(
                    "Fast head start-up",
                    "Sends each head waveform byte's write and read-back in one transfer instead \
                     of three, for a quicker start-up. Every byte is still read back and checked; \
                     if anything differs, the start-up stops, the head is capped and OpenDTF \
                     turns this off and uses the standard start-up next time. Built-in start-up \
                     only.",
                    switch(
                        k,
                        "prefs-fast-startup",
                        "Fast head start-up",
                        p.fast_startup,
                        |s: &mut State| s.set_prefs(|p| p.fast_startup = !p.fast_startup),
                    ),
                ),
                setting(
                    "Settings folder",
                    "",
                    value_text(
                        opendtf_protocol::startup::default_script_path()
                            .and_then(|p| p.parent().map(short_home))
                            .unwrap_or_else(|| "—".into()),
                    ),
                ),
            ]
            .into_iter()
            .chain(last.map(|l| {
                card_note(format!(
                    "Last start-up: {l} (also in startup.log in the settings folder)"
                ))
            }))
            .collect(),
        ),
    ];
    if crate::driver::shown() {
        out.push(driver_card(s, k));
        out.push(crate::view_usb_ports::card_el(s, k));
    }
    out
}

/// Windows: which USB driver the printer uses, and the switch between
/// OpenDTF's and the Lancelot driver (for Colorbox).
fn driver_card(s: &State, k: &Kit) -> El {
    use crate::driver::{self, DriverKind, Target};
    let d = driver::snapshot();
    let now = match (&d.switching, &d.kind) {
        (Some(Target::OpenDtf), _) => match d.step {
            driver::Step::Checking => "Checking that Colorbox is closed…",
            driver::Step::Closing => "Closing Colorbox…",
            driver::Step::Installing => "Switching to OpenDTF's driver…",
        }
        .to_string(),
        (Some(Target::Lancelot), _) => "Switching to the Lancelot driver…".to_string(),
        (None, _) if d.querying && d.kind.is_none() => "Checking…".to_string(),
        (None, Some(k)) => k.describe(),
        (None, None) => "Unknown (Windows didn't say)".to_string(),
    };
    let title = row()
        .w_full()
        .gap(10.0)
        .center_y()
        .child(card_title("USB driver"))
        .child(badge("Windows only", muted()));
    // With USB ports on, the switch acts on the port the printer is in.
    let here = s
        .usb_ports_active()
        .then(|| crate::usb_ports::snapshot().ports)
        .flatten()
        .and_then(|p| p.into_iter().find(|p| p.present))
        .map(|p| p.label);
    let current = match &here {
        Some(l) => format!("Current driver ({l})"),
        None => "Current driver".to_string(),
    };
    let mut rows = vec![setting(
        &current,
        "One driver at a time: OpenDTF prints through WinUSB, Colorbox through the Lancelot \
         driver. Close Colorbox before you switch, or Windows asks for a restart. You can keep \
         Colorbox installed.",
        row()
            .gap(12.0)
            .center_y()
            .child(value_text(now).key("prefs-driver-now"))
            .children(driver::scripts_dir().map(|_| {
                ghost(k, "Check again", "prefs-driver-refresh", |_: &mut State| {
                    driver::refresh()
                })
            })),
    )];
    if driver::scripts_dir().is_none() {
        rows.push(card_note(
            "The switch comes with the installed app (driver folder not found next to \
             OpenDTF.exe).",
        ));
    } else {
        let on = d.switching.is_none();
        let btn = |title: &'static str, key: &'static str, to: Target, primary: bool| {
            let mut b = Button::new(title).variant(if primary {
                ButtonVariant::Contrast
            } else {
                ButtonVariant::Neutral
            });
            if on {
                b = b.on_press(move |s: &mut State| s.switch_driver(to));
            } else {
                b = b.disabled(true);
            }
            b.build(k).key(key)
        };
        rows.push(
            row()
                .w_full()
                .px(18.0)
                .py(12.0)
                .gap(10.0)
                .center_y()
                .child(btn(
                    "Use with OpenDTF",
                    "prefs-driver-opendtf",
                    Target::OpenDtf,
                    d.kind != Some(DriverKind::OpenDtf),
                ))
                .child(btn(
                    "Switch back to Lancelot (Colorbox)",
                    "prefs-driver-lancelot",
                    Target::Lancelot,
                    false,
                )),
        );
    }
    if let Some((title, help)) = driver::colorbox_prompt(&d)
        && driver::scripts_dir().is_some()
    {
        // This page's button is "Use with OpenDTF".
        let help = help.replace("Install driver…", "Use with OpenDTF");
        rows.push(setting(
            title,
            &help,
            row()
                .gap(8.0)
                .center_y()
                .child(crate::view_printer_tools::close_colorbox_button(
                    k,
                    "prefs-driver-close-colorbox",
                )),
        ));
    } else if let Some(n) = d.note {
        rows.push(card_note(n).key("prefs-driver-note"));
    }
    card(Some(title), rows)
}

fn calibration(s: &State, k: &Kit) -> Vec<El> {
    use opendtf_protocol::motion::DEFAULT_MAX_TRAVEL;
    use opendtf_protocol::pass::PrintSpeed;
    use opendtf_protocol::profile::PrinterProfile;
    let (profile, err) = PrinterProfile::load();
    let travel = profile.effective_max_travel();
    let calibrated = profile.max_travel != DEFAULT_MAX_TRAVEL;
    let mut bidi = vec![];
    // The original M1630 prints at one speed (its jobs use the Medium value).
    let one_speed = !s.printer_model().has_speeds();
    let speeds: &[PrintSpeed] = if one_speed {
        &[PrintSpeed::Medium]
    } else {
        &PrintSpeed::ALL
    };
    for &speed in speeds {
        bidi.push(setting(
            if one_speed { "M1630" } else { speed.label() },
            match speed {
                _ if one_speed => "Two-way printing (one speed on the M1630 for now).",
                PrintSpeed::High => "Two-way printing at High speed.",
                PrintSpeed::Medium => "Two-way printing at Medium speed.",
                PrintSpeed::Low => "Two-way printing at Low speed.",
            },
            row()
                .gap(10.0)
                .center_y()
                .child(
                    Button::new("Print test…")
                        .variant(ButtonVariant::Outline)
                        .control_size(ControlSize::Small)
                        .on_press(move |s: &mut State| {
                            s.close_prefs();
                            s.request_align_test(speed);
                        })
                        .build(k)
                        .key(format!("prefs-align-test-{}", speed as usize)),
                )
                .child(stepper(s, k, speed)),
        ));
    }
    bidi.push(card_note(
        "Print test… prints one strip of 21 numbered blocks at that speed, both ways. Pick \
         the block whose lines look like one line, and OpenDTF sets that value. One step is \
         1/720 in (0.035 mm); + moves the passes coming back away from the capping side.",
    ));
    let travel_row = setting(
        "Carriage travel",
        "How far the carriage can go from home on this printer. Prints that would go further \
         are stopped in Preflight, before anything moves.",
        row()
            .gap(10.0)
            .center_y()
            .child(value_text(format!("{} counts", fmt_thousands(travel))))
            .child(if calibrated {
                badge("Measured", green())
            } else {
                badge("Not measured", amber())
            })
            .child(
                Button::new("Measure…")
                    .variant(ButtonVariant::Contrast)
                    .control_size(ControlSize::Small)
                    .on_press(|s: &mut State| s.travel_ask())
                    .build(k)
                    .key("prefs-travel-measure"),
            ),
    )
    .key("prefs-travel");
    let start_row = setting(
        "Print start from home",
        &format!(
            "Where printing begins (the X margin; Colorbox: 105 mm). Printable width at this \
             start: {}.",
            s.fmt_len(media::printable_width_mm(
                s.print.margin_mm,
                profile.max_travel
            ))
        ),
        field(s, k, F_MARGIN, "Print start from home", "mm", false),
    )
    .key("prefs-start-margin");
    let mut carriage = vec![travel_row, start_row];
    if let Some(e) = err {
        carriage.push(card_note(format!("printer.toml: {e}")).key("prefs-travel-err"));
    }
    if !calibrated {
        carriage.push(
            card_note(
                "Not measured: OpenDTF is using the M1630 Pro's travel. Other printers, like \
                 the original M1630, can stop shorter. Measure it once before printing wide \
                 sheets.",
            )
            .key("prefs-travel-note"),
        );
    }
    vec![
        card(Some(card_title("Two-way alignment")), bidi),
        white_edges_card(s, k),
        card(Some(card_title("Carriage")), carriage),
    ]
}

/// Calibration › White edges: the inflation new sheets start with, and the
/// white choke test that finds it.
fn white_edges_card(s: &State, k: &Kit) -> El {
    let v = s.prefs.prefs.inflate_px;
    let control = row()
        .gap(10.0)
        .center_y()
        .child(value_text(crate::choke::value_text_mm(v)).key("prefs-inflate-default"))
        .child(
            Button::new("Print test…")
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut State| {
                    s.close_prefs();
                    s.request_choke_test();
                })
                .build(k)
                .key("prefs-choke-test"),
        );
    card(
        Some(card_title("White edges")),
        vec![
            setting(
                "White inflation for new sheets",
                "How far the white sits inside the color (choke) or outside it (spread). \
                 Change it per sheet in White.",
                control,
            ),
            card_note(
                "Print test… prints 9 blocks from Choke 12 to Spread 12 px with this sheet's \
                 white settings. Press it on a dark scrap shirt and pick the cleanest edge. \
                 Run it again when you change film, powder or white ink.",
            ),
        ],
    )
}

pub(crate) fn fmt_thousands(v: impl std::fmt::Display) -> String {
    let s = v.to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// One speed's two-way alignment: −, value, +.
fn stepper(s: &State, k: &Kit, speed: opendtf_protocol::pass::PrintSpeed) -> El {
    use opendtf_protocol::pass::HOME_ADJUST_MAX;
    let v = s.prefs.prefs.bidi_adjust_for(speed);
    let i = speed as usize;
    let step = |title: &'static str, d: i32, key: String| {
        let mut b = Button::new(title).variant(ButtonVariant::Ghost);
        let next = (v + d).clamp(-HOME_ADJUST_MAX, HOME_ADJUST_MAX);
        if next == v {
            b = b.disabled(true);
        } else {
            b = b.on_press(move |s: &mut State| s.set_prefs(|p| p.bidi_adjust[i] = next));
        }
        b.build(k).key(key)
    };
    row()
        .gap(2.0)
        .center_y()
        .border(1.0, c(0x3a3f4a))
        .radius(8.0)
        .child(step("−", -1, format!("bidi-{}-minus", speed.name())))
        .child(
            row().w(40.0).center().child(
                text(format!("{v:+}"))
                    .font(crate::view_kit::NUM)
                    .color(txt())
                    .key(format!("bidi-{}-value", speed.name())),
            ),
        )
        .child(step("+", 1, format!("bidi-{}-plus", speed.name())))
}

fn maintenance(s: &State, k: &Kit) -> Vec<El> {
    use crate::print::{CLEAN_EVERY_CHOICES, MaintOp};
    let every = s.prefs.prefs.clean_every_passes;
    let since = s.passes_since_clean();
    let seg = crate::view_kit::Segmented::new(
        "clean-every",
        &["Off", "400", "800", "1600"],
        CLEAN_EVERY_CHOICES.iter().position(|m| *m == every),
        |s: &mut State, i| s.set_prefs(|p| p.clean_every_passes = CLEAN_EVERY_CHOICES[i.min(3)]),
    )
    .help(
        0,
        "No cleaning during a print (you can still ask for one from the control bar)",
    )
    .help(2, "Colorbox's setting")
    .build()
    // Settings rows: the control sizes to its labels; the description keeps the rest.
    .w(240.0);
    let frac = if every == 0 {
        0.0
    } else {
        (since as f32 / every as f32).clamp(0.0, 1.0)
    };
    let progress = col().w_full().gap(8.0).child(
        el().w(320.0)
            .h(6.0)
            .radius(3.0)
            .fill(well())
            .child(el().w(320.0 * frac).h(6.0).radius(3.0).fill(accent())),
    );
    let count = if every == 0 {
        format!("{since}")
    } else {
        format!("{since} of {every}")
    };
    let auto = card(
        Some(card_title("Automatic head cleaning")),
        vec![
            setting(
                "Clean during long prints",
                "Counted in printed passes, across jobs, like Colorbox (800).",
                seg,
            ),
            row()
                .w_full()
                .px(18.0)
                .py(12.0)
                .gap(20.0)
                .center_y()
                .child(
                    col()
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .gap(3.0)
                        .child(
                            text("Passes since last clean".to_string())
                                .font(BODY)
                                .color(txt()),
                        )
                        .child(progress),
                )
                .child(value_text(count).key("prefs-passes-since"))
                .child(ghost(k, "Reset", "prefs-clean-reset", |s: &mut State| {
                    s.set_prefs(|p| p.passes_since_clean = 0)
                })),
            card_note(
                "Cleans only at a safe point: after a pass that ends at the home side, between \
                 items on a gang sheet when one is close. The film never moves, so the print \
                 stays in register (≈ 45 s each). Any head cleaning or power flush resets the \
                 count.",
            ),
        ],
    );
    let ready = s.manual_ready();
    let why = ready.err().unwrap_or("");
    let run = |title: &'static str,
               help: &'static str,
               time: &'static str,
               key: &'static str,
               warn: bool,
               f: fn(&mut State)| {
        let mut b = Button::new(if warn { "Run…" } else { "Run" }).variant(if warn {
            ButtonVariant::Contrast
        } else {
            ButtonVariant::Neutral
        });
        if ready.is_ok() {
            b = b.on_press(move |s: &mut State| {
                s.close_prefs();
                f(s)
            });
        } else {
            b = b.disabled(true);
        }
        let mut btn = b.build(k).key(key);
        if !why.is_empty() {
            btn = btn.help(why.to_string());
        }
        let mut name = text(title.to_string()).font(BODY).color(txt());
        if warn {
            name = name.color(amber());
        }
        row()
            .w_full()
            .px(18.0)
            .py(12.0)
            .gap(20.0)
            .center_y()
            .child(
                col()
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0)
                    .gap(3.0)
                    .child(name)
                    .child(
                        text(help.to_string())
                            .font(CAPTION)
                            .color(muted())
                            .w_full()
                            .wrap(),
                    ),
            )
            .child(text(time.to_string()).font(CAPTION).color(muted()))
            .child(btn)
    };
    let now = card(
        Some(card_title("Run now")),
        vec![
            run(
                "Nozzle check",
                "Prints a test pattern to spot missing nozzles.",
                "≈ 20 s",
                "prefs-run-nozzle",
                false,
                |s| s.request_nozzle_check(),
            ),
            run(
                "Head cleaning",
                MaintOp::Clean.summary(),
                MaintOp::Clean.duration(),
                "prefs-run-clean",
                false,
                |s| s.request_maint(MaintOp::Clean),
            ),
            run(
                "Power flush",
                "A 5 s purge before a head cleaning, for clogged nozzles. Uses much more ink: \
                 check the waste ink bottle has room.",
                MaintOp::PowerFlush.duration(),
                "prefs-run-flush",
                true,
                |s| s.request_maint(MaintOp::PowerFlush),
            ),
            run(
                "Load ink",
                MaintOp::LoadInk.summary(),
                MaintOp::LoadInk.duration(),
                "prefs-run-load",
                false,
                |s| s.request_maint(MaintOp::LoadInk),
            ),
        ],
    );
    vec![now.key("maint-card-now"), auto.key("maint-card-auto")]
}

/// Settings › Schedule: scheduled maintenance, its history, and what keeps
/// it running (keep-awake, the day's first-connect offer).
fn schedule(s: &State, k: &Kit, layer: &mut Vec<El>) -> Vec<El> {
    let offer = s.prefs.prefs.daily_offer;
    let awake = s.prefs.prefs.keep_awake;
    let daily = card(
        None,
        vec![
            setting(
                "Keep this computer awake for schedules",
                "From 30 minutes before a scheduled run until it's done, the computer doesn't \
                 go to sleep (the screen still can). On battery power, the status bar warns \
                 you to plug in.",
                switch(
                    k,
                    "prefs-keep-awake",
                    "Keep this computer awake for schedules",
                    awake,
                    move |s: &mut State| s.set_prefs(|p| p.keep_awake = !awake),
                ),
            ),
            setting(
                "Offer Full maintenance on the day's first connect",
                "When OpenDTF first connects to the printer on a day with no print, nozzle check \
             or maintenance yet, it asks whether to run Full maintenance (about 2 minutes). \
             Off: it never asks.",
                switch(
                    k,
                    "prefs-daily-offer",
                    "Offer Full maintenance on the day's first connect",
                    offer,
                    move |s: &mut State| s.set_prefs(|p| p.daily_offer = !offer),
                ),
            ),
        ],
    );
    let mut cards: Vec<El> = crate::view_sched::cards(s, k, layer)
        .into_iter()
        .enumerate()
        .map(|(i, c)| c.key(format!("maint-card-sched-{i}")))
        .collect();
    cards.push(crate::view_sched::history(s, k).key("maint-card-history"));
    cards.push(daily.key("maint-card-daily"));
    cards
}

/// Settings › Ink & waste: white ink stirring and circulation, then the
/// waste ink bottle.
fn ink_waste(s: &State, k: &Kit) -> Vec<El> {
    let mut cards = white_ink(s, k);
    cards.push(crate::view_waste::card_el(s, k).key("maint-card-waste"));
    cards
}

// ── White ink ─────────────────────────────────────────────────────────

/// One white-ink number field ("Run" / "every"): its label resets the
/// value to the Lancelot default on a double-click.
fn white_field(s: &State, k: &Kit, i: usize, label: &str, a11y: &'static str, unit: &str) -> El {
    use prefs::{WhiteInk, white_get};
    let d = white_get(&WhiteInk::default(), i);
    let bad = s.prefs.white_bad[i].is_some();
    let field = NumberField::new(&s.prefs.white_fields[i])
        .label(a11y)
        .suffix(unit.to_string())
        .range(0.0..=100_000.0)
        .integer()
        .invalid(bad)
        .on_edit(move |s: &mut State| &mut s.prefs.white_fields[i])
        .on_commit(move |s: &mut State, v| s.commit_white_field(i, v))
        .build(k)
        .key(format!("prefs-white-{i}"))
        .w(if prefs::white_field_is_run(i) {
            78.0
        } else {
            92.0
        });
    row()
        .gap(6.0)
        .center_y()
        .child(
            text(label.to_string())
                .font(BODY)
                .color(muted())
                .cursor(Cursor::Pointer)
                .help(format!("Double-click to reset to {d} {unit}"))
                .on_double_press(move |s: &mut State| s.reset_white_value(i))
                .key(format!("prefs-white-{i}-label")),
        )
        .child(field)
}

/// A white-ink card: Stirring (`stir`) or Circulation.
fn white_card(s: &State, k: &Kit, stir: bool) -> El {
    use prefs::{W_LOOP_EVERY, W_LOOP_FOR, W_STIR_EVERY, W_STIR_FOR, WhiteInk, fmt_minutes};
    let w = s.prefs.prefs.white_ink;
    let d = WhiteInk::default();
    let (title, sub, verb, run, every, d_run, d_every, changed, fi, fe, note) = if stir {
        (
            "Stirring",
            "Mixes the white ink tank",
            "Stir",
            w.stir_for_s,
            w.stir_every_min,
            d.stir_for_s,
            d.stir_every_min,
            w.stir_changed(),
            W_STIR_FOR,
            W_STIR_EVERY,
            "A change takes effect right away.",
        )
    } else {
        (
            "Circulation",
            "Moves white ink through the lines",
            "Circulate",
            w.circulate_for_s,
            w.circulate_every_min,
            d.circulate_for_s,
            d.circulate_every_min,
            w.circulate_changed(),
            W_LOOP_FOR,
            W_LOOP_EVERY,
            "The next run comes one full interval after you change it.",
        )
    };
    let key = if stir { "stir" } else { "circulation" };
    let right = if changed {
        row()
            .gap(10.0)
            .center_y()
            .child(badge("Changed", txt()).key(format!("prefs-white-{key}-changed")))
            .child(
                LinkButton::new("Reset")
                    .on_press(move |s: &mut State| s.reset_white_card(stir))
                    .build(k)
                    .key(format!("prefs-white-{key}-reset")),
            )
    } else {
        row()
            .center_y()
            .child(text(sub.to_string()).font(CAPTION).color(muted()))
    }
    // The same title bar height with or without the pill.
    .h(20.0);
    let head = row()
        .w_full()
        .center_y()
        .gap(12.0)
        .child(card_title(title))
        .child(right);
    let mut errors = Vec::new();
    if s.prefs.white_bad[fi].is_some() {
        errors.push(format!(
            "Run time must be {} to {} s. Keeping {run} s.",
            opendtf_usb::maint::WHITE_WORK_S_RANGE.start(),
            opendtf_usb::maint::WHITE_WORK_S_RANGE.end()
        ));
    }
    if s.prefs.white_bad[fe].is_some() {
        errors.push(format!(
            "Interval must be {} to {} min. Keeping {}.",
            opendtf_usb::maint::WHITE_INTERVAL_MIN_RANGE.start(),
            opendtf_usb::maint::WHITE_INTERVAL_MIN_RANGE.end(),
            fmt_minutes(every)
        ));
    }
    let hint = if !errors.is_empty() {
        text(errors.join(" ")).font(CAPTION).color(error_text())
    } else if changed {
        text(format!(
            "Lancelot default: {d_run} s every {}.",
            fmt_minutes(d_every)
        ))
        .font(CAPTION)
        .color(muted())
    } else {
        text(format!("Lancelot default. {note}"))
            .font(CAPTION)
            .color(muted())
    };
    let body = row()
        .w_full()
        .px(18.0)
        .py(14.0)
        .gap(14.0)
        .center_y()
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(3.0)
                .child(
                    text(format!("{verb} for {run} s, every {}", fmt_minutes(every)))
                        .font(BODY)
                        .color(txt())
                        .key(format!("prefs-white-{key}-summary")),
                )
                .child(hint.w_full().wrap().key(format!("prefs-white-{key}-hint"))),
        )
        .child(white_field(
            s,
            k,
            fi,
            "Run",
            if stir {
                "Stir run time"
            } else {
                "Circulation run time"
            },
            "s",
        ))
        .child(white_field(
            s,
            k,
            fe,
            "every",
            if stir {
                "Stir interval"
            } else {
                "Circulation interval"
            },
            "min",
        ));
    card(Some(head), vec![body]).key(format!("prefs-white-{key}"))
}

fn white_ink(s: &State, k: &Kit) -> Vec<El> {
    let (sent, status) = s.white_ink_status();
    let at_defaults = s.white_ink_at_defaults();
    let mut reset = Button::new("Reset to Lancelot defaults")
        .variant(ButtonVariant::Outline)
        .control_size(ControlSize::Small)
        .leading_with(|col| icon(&crate::icons::RESET, 13.0).color(col))
        .disabled(at_defaults);
    if at_defaults {
        reset = reset.help("Already at Lancelot defaults");
    } else {
        reset = reset.on_press(|s: &mut State| s.reset_white_ink());
    }
    let status_row = row()
        .w_full()
        .gap(12.0)
        .center_y()
        .child(
            row()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(8.0)
                .center_y()
                .child(
                    el().size(7.0, 7.0)
                        .radius(3.5)
                        .fill(if sent { green() } else { amber() }),
                )
                .child(
                    text(status)
                        .font(BODY)
                        .color(muted())
                        .key("prefs-white-status"),
                ),
        )
        .child(reset.build(k).key("prefs-white-reset"));
    let para = |t: &str| {
        text(t.to_string())
            .font(CAPTION)
            .color(muted())
            .w_full()
            .wrap()
    };
    let info = row()
        .key("prefs-white-info")
        .w_full()
        .gap(10.0)
        .px(14.0)
        .py(12.0)
        .radius(10.0)
        .fill(panel())
        .child(icon(&crate::icons::INFO, 16.0).color(muted()).mt(1.0))
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(6.0)
                .child(para(
                    "OpenDTF pauses stirring and circulation while it prints, cleans or moves the \
                     head or film, and turns them back on afterwards, like Colorbox. The printer \
                     keeps its schedule when no computer is connected. Run times: 10 to 120 s. \
                     Intervals: 1 min to 24 h.",
                ))
                .child(para(
                    "Print rarely? Both only run while the printer is on. Leave it on between \
                     print days, or use the printer's holiday mode for long breaks.",
                )),
        );
    let kick = s.prefs.prefs.white_kick;
    let kick_card = card(
        None,
        vec![setting(
            "Stir and circulate after start-up",
            "Right after the printer is ready (switched on, or already on when OpenDTF \
             connects), the white ink is stirred and circulated once, for your run times; then \
             your timing above applies. The printer's White Ink Stirring and Cycle switches \
             must be on.",
            switch(
                k,
                "prefs-white-kick",
                "Stir and circulate after start-up",
                kick,
                move |s: &mut State| s.set_prefs(|p| p.white_kick = !kick),
            ),
        )],
    );
    vec![
        white_card(s, k, true),
        white_card(s, k, false),
        kick_card,
        status_row,
        info,
    ]
}

fn panel_page(s: &State, k: &Kit) -> Vec<El> {
    let p = &s.prefs.prefs;
    vec![card(
        None,
        vec![
            setting(
                "Keep the printer's panel on the ready screen",
                "While idle, OpenDTF refreshes the panel every 1.5 s, as the vendor software \
                 does, and answers its keys: LEFT / RIGHT move the carriage, DOWN / UP the film, \
                 RETURN homes and caps, ENTER opens the panel menu. During a print, RETURN then \
                 ENTER cancels it. Off leaves the panel alone (keys and the cutting switch are \
                 ignored, and the CLI can use the printer while OpenDTF runs).",
                switch(
                    k,
                    "prefs-keep-alive",
                    "Keep the printer's panel on the ready screen",
                    p.keep_alive,
                    |s: &mut State| s.set_prefs(|p| p.keep_alive = !p.keep_alive),
                ),
            ),
            if s.printer_model().has_cutter() {
                setting(
                    "Manual cutter (Film Cutting Switch)",
                    "Hold the printer's Film Cutting Switch for a moment to cut the film where it \
                     is (no feed). Off: the switch is ignored. Needs the panel setting above.",
                    switch(
                        k,
                        "manual-cutter",
                        "Manual cutter (Film Cutting Switch)",
                        p.manual_cutter,
                        |s: &mut State| s.set_prefs(|p| p.manual_cutter = !p.manual_cutter),
                    ),
                )
            } else {
                setting(
                    "Manual cutter (Film Cutting Switch)",
                    "OpenDTF doesn't drive the M1630's cutter yet: cut the film by hand.",
                    value_text("Off"),
                )
            },
        ],
    )]
}

// ── Business ──────────────────────────────────────────────────────────

fn costs(s: &State, k: &Kit) -> Vec<El> {
    vec![card(
        None,
        vec![
            col()
                .w_full()
                .px(18.0)
                .py(14.0)
                .child(crate::view_project::prices_body(s, k)),
            card_note(
                "Used for the cost estimates in the status bar and the print dialog. Saved in \
                 prices.json next to the other settings.",
            ),
        ],
    )]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_filters_pages_by_title_and_keywords() {
        assert_eq!(prefs::pages_for("", true).len(), Page::ALL.len());
        assert_eq!(
            prefs::pages_for("power flush", true),
            vec![Page::Maintenance]
        );
        assert_eq!(prefs::pages_for("waste", true), vec![Page::InkWaste]);
        assert_eq!(prefs::pages_for("awake", true), vec![Page::Schedule]);
        assert!(prefs::pages_for("stir", true).contains(&Page::InkWaste));
        assert!(prefs::pages_for("schedule", true).contains(&Page::Schedule));
        assert!(!prefs::pages_for("schedule", true).contains(&Page::Maintenance));
        assert_eq!(prefs::pages_for("ALIGN", true), vec![Page::Calibration]);
        assert!(prefs::pages_for("driver", true).contains(&Page::Connection));
        assert!(prefs::pages_for("theme", true).contains(&Page::Appearance));
        assert!(prefs::pages_for("printer", true).contains(&Page::Connection));
        assert!(prefs::pages_for("zzzz nothing", true).is_empty());
    }

    #[test]
    fn old_tabs_open_their_new_pages() {
        assert_eq!(Page::from_old_tab(0), Page::Media);
        assert_eq!(Page::from_old_tab(1), Page::Appearance);
        assert_eq!(Page::from_old_tab(2), Page::General);
        assert_eq!(Page::from_old_tab(3), Page::Connection);
        assert_eq!(Page::from_old_tab(4), Page::Costs);
        assert_eq!(Page::from_old_tab(99), Page::Costs);
    }

    #[test]
    fn every_page_has_a_group_and_sidebar_order_follows_groups() {
        let groups: Vec<&str> = Page::ALL.iter().map(|p| p.group()).collect();
        let mut seen: Vec<&str> = vec![];
        for g in groups {
            if seen.last() != Some(&g) {
                assert!(!seen.contains(&g), "group {g} is split in the sidebar");
                seen.push(g);
            }
        }
        assert_eq!(seen, Page::GROUPS.to_vec());
    }

    #[test]
    fn stepping_moves_within_the_shown_pages() {
        let all = Page::ALL.to_vec();
        assert_eq!(Page::General.step(&all, 1), Page::Appearance);
        assert_eq!(Page::General.step(&all, -1), Page::General);
        assert_eq!(Page::Costs.step(&all, 1), Page::Pricing);
        assert_eq!(Page::Pricing.step(&all, 1), Page::Pricing);
        let some = vec![Page::Connection, Page::Maintenance];
        assert_eq!(Page::Connection.step(&some, 1), Page::Maintenance);
        assert_eq!(Page::General.step(&some, 1), Page::Connection);
    }

    #[test]
    fn thousands_separators() {
        assert_eq!(fmt_thousands(13786), "13,786");
        assert_eq!(fmt_thousands(800), "800");
        assert_eq!(fmt_thousands(1000000), "1,000,000");
    }

    mod white_ink_ui {
        use rune::{Env, KeyEvent, Mods, Runtime};

        use crate::prefs::{Page, W_LOOP_FOR, W_STIR_EVERY, WhiteInk};
        use crate::{State, view};

        fn app(f: impl FnOnce(&mut State)) -> Runtime<State> {
            let mut s = State::default();
            s.open_prefs();
            s.prefs_open_page(Page::InkWaste);
            f(&mut s);
            let mut rt = Runtime::new(s, view::view, (1440.0, 900.0), Env::new(true, 1.0));
            rt.frame(0.0);
            for _ in 0..30 {
                rt.frame(1.0 / 60.0);
            }
            rt
        }

        fn find(rt: &Runtime<State>, key: &str) -> Option<[f32; 4]> {
            rt.elements()
                .into_iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some(key))
                .map(|e| e.rect)
        }

        fn mid(rt: &Runtime<State>, key: &str) -> (f32, f32) {
            let r = find(rt, key).unwrap_or_else(|| panic!("no {key}"));
            (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0)
        }

        fn click(rt: &mut Runtime<State>, key: &str, times: usize) {
            let at = mid(rt, key);
            rt.pointer_move(at.0, at.1);
            for _ in 0..times {
                rt.pointer_down(at.0, at.1);
                rt.pointer_up(at.0, at.1);
            }
            for _ in 0..5 {
                rt.frame(1.0 / 60.0);
            }
        }

        #[test]
        fn each_card_shows_on_its_new_page() {
            // (page, cards it shows, cards it no longer shows)
            let cases: [(Page, &[&str], &[&str]); 3] = [
                (
                    Page::Maintenance,
                    &["maint-card-now", "maint-card-auto"],
                    &["maint-card-waste", "maint-card-daily", "maint-card-history"],
                ),
                (
                    Page::Schedule,
                    &[
                        "maint-card-sched-0",
                        "maint-card-history",
                        "maint-card-daily",
                    ],
                    &["maint-card-now", "maint-card-waste"],
                ),
                (
                    Page::InkWaste,
                    &["prefs-white-stir", "prefs-white-kick", "maint-card-waste"],
                    &["maint-card-now", "maint-card-daily"],
                ),
            ];
            for (page, shown, gone) in cases {
                let rt = app(|s| s.prefs_open_page(page));
                for k in shown {
                    assert!(find(&rt, k).is_some(), "{page:?} should show {k}");
                }
                for k in gone {
                    assert!(find(&rt, k).is_none(), "{page:?} should not show {k}");
                }
            }
            // Run now comes first on Maintenance.
            let rt = app(|s| s.prefs_open_page(Page::Maintenance));
            let now = find(&rt, "maint-card-now").unwrap();
            let auto = find(&rt, "maint-card-auto").unwrap();
            assert!(now[1] < auto[1], "Run now above automatic cleaning");
        }

        #[test]
        fn double_clicking_a_label_resets_that_value() {
            let mut rt = app(|s| {
                s.commit_white_field(W_STIR_EVERY, Some(20.0));
                s.commit_white_field(W_LOOP_FOR, Some(90.0));
            });
            click(&mut rt, &format!("prefs-white-{W_STIR_EVERY}-label"), 2);
            let w = rt.state.prefs.prefs.white_ink;
            assert_eq!(w.stir_every_min, 30);
            assert_eq!(w.circulate_for_s, 90, "the other values stay");
            // A single click does nothing.
            click(&mut rt, &format!("prefs-white-{W_LOOP_FOR}-label"), 1);
            assert_eq!(rt.state.prefs.prefs.white_ink.circulate_for_s, 90);
        }

        #[test]
        fn a_changed_card_shows_changed_and_its_own_reset() {
            let mut rt = app(|s| {
                s.commit_white_field(W_STIR_EVERY, Some(20.0));
                s.commit_white_field(W_LOOP_FOR, Some(90.0));
            });
            assert!(find(&rt, "prefs-white-stir-changed").is_some());
            assert!(find(&rt, "prefs-white-circulation-changed").is_some());
            click(&mut rt, "prefs-white-stir-reset", 1);
            let w = rt.state.prefs.prefs.white_ink;
            assert!(!w.stir_changed());
            assert_eq!(w.circulate_for_s, 90);
            assert!(find(&rt, "prefs-white-stir-changed").is_none());
            assert!(find(&rt, "prefs-white-stir-reset").is_none());
            assert!(find(&rt, "prefs-white-circulation-reset").is_some());
        }

        #[test]
        fn the_page_reset_is_greyed_out_at_the_defaults() {
            let mut rt = app(|_| {});
            assert!(rt.state.white_ink_at_defaults());
            click(&mut rt, "prefs-white-reset", 1);
            assert_eq!(rt.state.prefs.prefs.white_ink, WhiteInk::default());
            let mut rt = app(|s| s.commit_white_field(W_STIR_EVERY, Some(20.0)));
            click(&mut rt, "prefs-white-reset", 1);
            assert_eq!(rt.state.prefs.prefs.white_ink, WhiteInk::default());
        }

        #[test]
        fn typing_an_out_of_range_run_time_is_refused_and_shown() {
            let mut rt = app(|_| {});
            click(&mut rt, &format!("prefs-white-{W_LOOP_FOR}"), 1);
            let key = |rt: &mut Runtime<State>, key: rune::Key| {
                rt.key(KeyEvent {
                    key,
                    mods: Mods::default(),
                })
            };
            key(&mut rt, rune::Key::End);
            for _ in 0..4 {
                key(&mut rt, rune::Key::Backspace);
            }
            for ch in "200".chars() {
                rt.key(KeyEvent {
                    key: rune::Key::Text(ch.to_string()),
                    mods: Mods::default(),
                });
            }
            rt.key(KeyEvent {
                key: rune::Key::Enter,
                mods: Mods::default(),
            });
            rt.frame(1.0 / 60.0);
            assert_eq!(rt.state.prefs.prefs.white_ink.circulate_for_s, 60);
            assert_eq!(rt.state.prefs.white_bad[W_LOOP_FOR], Some(200.0));
        }
    }
}
