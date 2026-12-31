//! The Settings window (⌘,): a sidebar of pages grouped by what you're doing
//! (App, Sheets & jobs, Printer, Business) with a search, and one page of
//! setting cards at a time. Every change applies and saves at once
//! (`State::set_prefs`); new-sheet defaults apply to the next new sheet
//! (File → New) and the next launch.

use rune::tok::type_;
use rune::{Cursor, El, Key, Tx, col, el, icon, row, text};
use rune_kit::{
    Button, ButtonVariant, ControlSize, Dialog, Kit, Link as LinkButton, NumberField,
    SegmentedControl, Select, SelectAppearance, SelectOption, Switch, TextInput,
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
const SIDEBAR_W: f32 = 220.0;
/// The page content's widest: left-aligned, never centered.
const CONTENT_MAX_W: f32 = 1100.0;
/// The footer's height (Changes save automatically · Done).
const FOOTER_H: f32 = 58.0;
/// Every dropdown, field and segmented control: one width, one edge.
pub(crate) const CONTROL_W: f32 = 216.0;
/// A select's popup width inside a card row.
const SELECT_W: f32 = CONTROL_W;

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
    // A merged page (Schedule, Pricing…) shows the page that holds it.
    let open = s.prefs.page.canonical();
    let page = if pages.contains(&open) || pages.is_empty() {
        open
    } else {
        pages[0]
    };
    let body = row()
        .w_full()
        .h(WIN_H - FOOTER_H)
        .child(sidebar(s, k, &pages, page))
        .child(
            col().grow(1.0).shrink().min_w(0.0).h_full().child(
                col()
                    .w_full()
                    .grow(1.0)
                    .min_h(0.0)
                    .scroll(rune::ScrollSpec {
                        stick_bottom: false,
                    })
                    .child(
                        // Left-aligned after the sidebar, filling the width
                        // (up to CONTENT_MAX_W).
                        row().w_full().px(32.0).child(
                            col()
                                .key("prefs-body")
                                .w_full()
                                .max_w(CONTENT_MAX_W)
                                .pt(18.0)
                                .pb(28.0)
                                .gap(16.0)
                                .children((!pages.is_empty()).then(|| page_header(page)))
                                .children(if pages.is_empty() {
                                    vec![
                                        text("No settings match your search.".to_string())
                                            .font(BODY)
                                            .color(muted()),
                                    ]
                                } else {
                                    page_body(s, k, layer, page)
                                }),
                        ),
                    ),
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
            text("Changes save automatically.".to_string())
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
    Dialog::new("prefs", "Settings")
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
    // The sidebar scrolls on its own and stays above the footer.
    let mut list = col()
        .key("prefs-sidebar")
        .w(SIDEBAR_W)
        .h_full()
        .min_h(0.0)
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .fill(panel())
        .border_sides([0.0, 1.0, 0.0, 0.0], line())
        .px(12.0)
        .py(18.0)
        .gap(16.0)
        .child(
            text("Settings".to_string())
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
                .child(
                    text(
                        "The M1630's pages, Print defaults and the Hot folder are hidden while \
                         printer tools are off."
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
        Page::Printers => "printers",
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
        .gap(3.0)
        .pb(4.0)
        .child(
            text(p.title().to_string())
                .font(type_::TITLE)
                .color(txt())
                .key("prefs-title"),
        )
        .child(
            text(p.description().to_string())
                .font(CAPTION)
                .color(muted())
                .w_full()
                .wrap(),
        )
}

fn page_body(s: &State, k: &Kit, layer: &mut Vec<El>, p: Page) -> Vec<El> {
    // A page shows its own groups, then those of the pages merged into it
    // (General: Appearance, Printer tools; Maintenance: Schedule, Ink &
    // waste; …), so every setting they had is still here.
    if let Some(only) = s.prefs.scene_section {
        return section_body(s, k, layer, only);
    }
    let mut out = section_body(s, k, layer, p);
    for m in p.merged() {
        out.extend(section_body(s, k, layer, *m));
    }
    out
}

/// One old page's groups.
fn section_body(s: &State, k: &Kit, layer: &mut Vec<El>, p: Page) -> Vec<El> {
    match p {
        Page::General => general(s, k, layer),
        Page::Appearance => appearance(s, k),
        Page::PrinterTools => crate::view_printer_tools::page(s, k),
        Page::Updates => crate::view_update::page(s, k),
        Page::Media => media_page(s, k, layer),
        Page::ShirtSizes => {
            // The shirt sizes keep their own two-column cards, under a label.
            let mut v = vec![row().w_full().px(2.0).child(card_title("Shirt sizes"))];
            v.extend(crate::view_shirt::page(s, k));
            v
        }
        Page::PrintDefaults => print_defaults(s, k),
        Page::HotFolder => hot_folder(s, k),
        Page::Connection => connection(s, k, layer),
        Page::Printers => printers_page(s, k),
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
/// A group: its label above (small, uppercase, with a "?" on the right
/// where the guide has a section), then its rows in one box split by
/// hairlines.
pub(crate) fn card(title: Option<El>, rows: Vec<El>) -> El {
    let mut box_ = col()
        .w_full()
        .fill(card_fill())
        .border(1.0, line())
        .radius(10.0)
        .clip_rounded(10.0);
    let empty = rows.is_empty();
    for (i, r) in rows.into_iter().enumerate() {
        if i > 0 {
            box_ = box_.child(el().w_full().h(1.0).fill(line()));
        }
        box_ = box_.child(r);
    }
    match title {
        Some(t) => col()
            .w_full()
            .gap(6.0)
            .child(row().w_full().px(2.0).center_y().child(t))
            .children((!empty).then_some(box_)),
        None => box_,
    }
}

/// A group's label: small, uppercase, muted.
pub(crate) fn card_title(t: &str) -> El {
    text(t.to_uppercase()).font(GROUP).color(muted()).grow(1.0)
}

/// A setting row: the name and a short help line on the left, the control
/// on the right.
pub(crate) fn setting(name: &str, help: &str, control: El) -> El {
    row()
        .w_full()
        .px(14.0)
        .py(9.0)
        .min_h(44.0)
        .gap(16.0)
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
        .px(14.0)
        .py(10.0)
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
        .w(CONTROL_W)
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
        .width(Some(CONTROL_W))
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
                    "A grid line every this far; snap with View › Snap to › Grid.",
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
                "Keeps a recovery copy; never overwrites your project.",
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
        .width(Some(CONTROL_W))
        .build(k);
    vec![card(
        Some(card_title("Appearance")),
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
    .width(Some(CONTROL_W))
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
            "Use these for the open sheet",
            "New sheets and File › New use them automatically.",
            ghost(k, "Apply", "prefs-apply", |s: &mut State| {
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
                "Slower is sharper and takes longer; per sheet in Output.",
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
                    "Images, PDFs, ZIPs and projects saved there become sheets in the queue.",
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
                    "Nest files saved together, or one sheet each.",
                    layout,
                ),
                setting(
                    "Move processed files",
                    &format!("Into “{DONE}” when queued, or “{FAILED}” with a note if unreadable."),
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
pub(crate) fn status_chip(st: opendtf_protocol::printers::Status) -> El {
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
        (_, Status::Alpha) => p.status_text.clone().unwrap_or_else(|| {
            format!(
                "Not yet tried on a real {}: watch the first head clean and the first print.",
                p.short_name
            )
        }),
    }
}

/// The user guide and Windows page sections the cards' "?" buttons open.
pub const GUIDE_PROFILE: &str = "https://opendtf.dev/docs/guide/getting-started#printer-model";
pub const GUIDE_STARTUP: &str = "https://opendtf.dev/docs/guide/getting-started#first";
pub const GUIDE_DRIVER: &str = "https://opendtf.dev/docs/windows#the-printer-driver";
pub const GUIDE_WHITE_INK: &str = "https://opendtf.dev/docs/guide/maintenance#white-ink-timing";
pub const GUIDE_PANEL: &str = "https://opendtf.dev/docs/guide/settings#front-panel";
pub const GUIDE_PRINTERS: &str = "https://opendtf.dev/docs/guide/printing#system-printing";

/// A card title with a small "?" that opens its guide section.
fn help_title(k: &Kit, title: &str, url: &'static str) -> El {
    row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(card_title(title))
        .child(
            Button::new("?")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    if tx.open_url(url).is_err() {
                        s.message = Some(format!("Couldn't open the browser: {url}"));
                    }
                })
                .build(k)
                .label(format!("Help: {title}"))
                .key(format!(
                    "prefs-help-{}",
                    title.to_lowercase().replace(' ', "-")
                )),
        )
}

/// One line about what a profile sets: travel · pump timing · where from.
fn profile_summary(m: opendtf_protocol::model::PrinterModel) -> String {
    use opendtf_protocol::printers::Flush;
    let p = m.printer();
    let (profile, _) = opendtf_protocol::profile::PrinterProfile::load_for(m.key());
    let travel = if profile.max_travel != opendtf_protocol::motion::DEFAULT_MAX_TRAVEL {
        format!(
            "{} counts measured",
            fmt_thousands(profile.effective_max_travel())
        )
    } else {
        format!("{} counts", fmt_thousands(p.travel_default))
    };
    let pump = match p.pump.flush {
        Flush::SoakThenClean => "M1630 Pro pump timing",
        Flush::CappedRun => "Wellprint pump timing",
    };
    let from = if p.source.is_some() {
        "loaded file"
    } else {
        "built in"
    };
    format!("{travel} · {pump} · {from}")
}

/// Settings › M1630: the chosen printer profile, its status, Details…
/// and Change….
fn model_card(s: &State, k: &Kit) -> El {
    use opendtf_protocol::model::PrinterModel;
    let chosen = s.prefs.prefs.printer_model;
    let (name, chip, summary) = match chosen {
        Some(m) => (
            m.printer().name.clone(),
            Some(status_chip(m.status())),
            profile_summary(m),
        ),
        None => (
            "Not chosen yet".to_string(),
            None,
            "Printing and maintenance wait until you choose.".to_string(),
        ),
    };
    let details = if s.prefs.profile_details {
        "Hide details"
    } else {
        "Details…"
    };
    let mut rows = vec![
        row()
            .w_full()
            .px(18.0)
            .py(12.0)
            .gap(12.0)
            .center_y()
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
                            .child(text(name).font(BODY).color(txt()))
                            .children(chip),
                    )
                    .child(text(summary).font(CAPTION).color(muted()).w_full().wrap()),
            )
            .children(chosen.is_some().then(|| {
                Button::new(details)
                    .variant(ButtonVariant::Neutral)
                    .on_press(|s: &mut State| s.prefs.profile_details = !s.prefs.profile_details)
                    .build(k)
                    .key("prefs-profile-details")
            }))
            .child(
                Button::new("Change…")
                    .variant(ButtonVariant::Neutral)
                    .on_press(|s: &mut State| s.prefs.profile_change_open = true)
                    .build(k)
                    .key("prefs-profile-change"),
            ),
    ];
    if let Some(m) = chosen {
        if s.prefs.profile_details {
            rows.push(card_note(profile_details(m)));
        }
        if m.status() == opendtf_protocol::printers::Status::Alpha
            && !matches!(m, PrinterModel::Loaded(_))
        {
            rows.push(card_note(
                "Alpha: watch the first head clean and the first print; measure the carriage \
                 travel before printing wide.",
            ));
        }
    }
    card(Some(help_title(k, "Printer profile", GUIDE_PROFILE)), rows).key("prefs-model-card")
}

/// Change…: every profile for this printer, with its status, and Load a
/// profile file….
fn profile_change_dialog(s: &State, k: &Kit, layer: &mut Vec<El>) {
    use opendtf_protocol::model::PrinterModel;
    if !s.prefs.profile_change_open {
        return;
    }
    let chosen = s.prefs.prefs.printer_model;
    // The two M1630s as cards with their signs (board 45); loaded profiles
    // below as rows.
    let mut list = col().w_full().gap(2.0).child(
        col()
            .w_full()
            .gap(8.0)
            .pb(8.0)
            .child(crate::view_m1630::cards(
                "prefs-profile",
                chosen.filter(|m| matches!(m, PrinterModel::Pro | PrinterModel::Original)),
                |s: &mut State, m| s.set_printer_model(m),
            ))
            .child(crate::view_m1630::help()),
    );
    for m in PrinterModel::available()
        .into_iter()
        .filter(|m| !matches!(m, PrinterModel::Pro | PrinterModel::Original))
    {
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
        list = list.child(
            row()
                .key(format!("prefs-profile-{}", m.key()))
                .role("radio")
                .label(p.name.clone())
                .focusable(true)
                .w_full()
                .px(12.0)
                .py(10.0)
                .gap(12.0)
                .radius(8.0)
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
    let disclaimer = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(
            text(
                "No warranty (AGPL v3). Alpha and beta profiles haven't been tested by the \
                 OpenDTF team.",
            )
            .font(CAPTION)
            .color(muted())
            .grow(1.0)
            .shrink()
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
        );
    let footer = row()
        .w_full()
        .px(16.0)
        .py(12.0)
        .gap(8.0)
        .center_y()
        .child(
            Button::new("Load a profile file…")
                .variant(ButtonVariant::Neutral)
                .on_press(|s: &mut State, tx: &mut Tx| s.choose_profile_file(tx))
                .build(k)
                .key("prefs-profile-load"),
        )
        .child(el().grow(1.0))
        .child(
            Button::new("Done")
                .variant(ButtonVariant::Contrast)
                .on_press(|s: &mut State| s.prefs.profile_change_open = false)
                .build(k)
                .key("prefs-profile-done"),
        );
    Dialog::new("prefs-profile-change", "Printer profile")
        .description("Printers on the same board look alike over USB; pick yours.")
        .width(560.0)
        .fit()
        .body_padded(true)
        .open(true)
        .on_close(|s: &mut State| s.prefs.profile_change_open = false)
        .child(col().w_full().gap(12.0).child(list).child(disclaimer))
        .footer(footer)
        .build(k, layer);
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

/// The settings folder (where start-up files, logs and profiles live).
fn settings_dir() -> Option<std::path::PathBuf> {
    opendtf_protocol::startup::default_script_path().and_then(|p| p.parent().map(Into::into))
}

/// "Show in Finder" / "Show in Explorer" / "Open folder".
fn open_folder_label() -> &'static str {
    if cfg!(target_os = "macos") {
        "Show in Finder"
    } else if cfg!(windows) {
        "Show in Explorer"
    } else {
        "Open folder"
    }
}

/// Open a folder in the system's file manager.
fn open_folder(dir: &std::path::Path) {
    let prog = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(windows) {
        "explorer"
    } else {
        "xdg-open"
    };
    if let Err(e) = std::process::Command::new(prog).arg(dir).spawn() {
        crate::support::info(format!("settings: couldn't open the folder: {e}"));
    }
}

/// Settings › Printers › M1630: the M1630 only. Status, printer
/// profile, start-up, and on Windows the USB driver.
fn connection(s: &State, k: &Kit, _layer: &mut Vec<El>) -> Vec<El> {
    let script = device::script_saved();
    let (dot, _) = crate::view::link_chip(s);
    let started = if script {
        "started with your recorded start-up"
    } else {
        "started with the built-in start-up"
    };
    let status_card = row()
        .key("prefs-status-card")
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
                .child(text(s.printer_name()).font(BODY).color(txt()))
                .child(
                    text(if s.link == Link::Ready {
                        format!("Ready · USB · {started}")
                    } else {
                        link_status(s)
                    })
                    .font(CAPTION)
                    .color(muted())
                    .w_full()
                    .wrap(),
                ),
        );
    let startup = card(
        Some(help_title(k, "Start-up", GUIDE_STARTUP)),
        startup_rows(s, k),
    )
    .key("prefs-startup-card");
    let mut out = vec![status_card, model_card(s, k), startup];
    if crate::driver::shown() {
        out.push(driver_card(s, k));
    }
    out
}

/// The Start-up card's rows (Settings › M1630 and the M1630's Details…).
fn startup_rows(s: &State, k: &Kit) -> Vec<El> {
    let p = &s.prefs.prefs;
    let last = s.device.lock().ok().and_then(|d| d.last_startup.clone());
    let script = device::script_saved();
    let folder = settings_dir();
    vec![
        setting(
            "Start-up",
            if script {
                "Recorded start-up file in the settings folder."
            } else {
                "Built in, generated by OpenDTF."
            },
            value_text(if script { "Recorded" } else { "Built in" }),
        ),
        setting(
            "Fast head start-up",
            "Quicker start-up; every byte is still checked.",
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
            &last
                .map(|l| format!("Last start-up: {l} (startup.log)"))
                .unwrap_or_default(),
            match folder {
                Some(dir) => Button::new(open_folder_label())
                    .variant(ButtonVariant::Neutral)
                    .on_press(move |_: &mut State| open_folder(&dir))
                    .build(k)
                    .key("prefs-settings-folder"),
                None => value_text("—"),
            },
        ),
    ]
}

/// The M1630's Details… (board 43): the printer details sheet, with the
/// Settings › M1630 cards in its tabs (General, USB driver on Windows,
/// Maintenance). No Remove printer: the M1630 is the app's own printer.
fn m1630_sheet(s: &State, k: &Kit, layer: &mut Vec<El>) {
    use crate::view_details::{Head, Kind, head_line, sheet};
    if !s.m1630_details {
        return;
    }
    let script = device::script_saved();
    let (dot, chip) = crate::view::link_chip(s);
    let name = s.printer_name();
    let state = chip
        .strip_prefix(&format!("{name} · "))
        .map(str::to_string)
        .unwrap_or_else(|| match chip.strip_prefix(&format!("{name} ")) {
            Some("ready") => "Ready".into(),
            Some(r) => r.to_string(),
            None if chip == "Printer not connected" => "Not connected".into(),
            None => chip.clone(),
        });
    let chosen = s.prefs.prefs.printer_model;
    let mut parts = vec!["USB".to_string()];
    if s.link == Link::Ready {
        parts.push(
            if script {
                "Started with your recorded start-up"
            } else {
                "Started with the built-in start-up"
            }
            .into(),
        );
    }
    let note = chosen.map(|m| {
        let mut n = format!("{} · {}", m.printer().name, profile_summary(m));
        if m.status() == opendtf_protocol::printers::Status::Alpha {
            n += ". Alpha: watch the first head clean and the first print.";
        }
        n
    });
    let warn =
        (!matches!(s.link, Link::Ready | Link::Absent | Link::Checking)).then(|| link_status(s));
    let head = Head {
        name,
        badge: chosen.map(|m| status_chip(m.status())),
        change: Some(
            Button::new("Change…")
                .variant(ButtonVariant::Ghost)
                .on_press(|s: &mut State| s.prefs.profile_change_open = true)
                .build(k)
                .key("m1630-profile-change"),
        ),
        state,
        state_color: c(dot),
        warn,
        line: head_line(&[], &parts),
        note,
    };
    let usb_tab = crate::driver::shown();
    let tabs: Vec<&str> = if usb_tab {
        vec!["General", "USB driver", "Maintenance"]
    } else {
        vec!["General", "Maintenance"]
    };
    let tab = s.details_tab(Kind::M1630, tabs.len());
    let maint_tab = tabs.len() - 1;
    let body = if tab == 0 {
        // The profile is in the header (its line under the name).
        let mut rows = startup_rows(s, k);
        rows.push(setting(
            "Calibration and maintenance",
            "Their own Settings pages, as today.",
            Button::new("Open…")
                .variant(ButtonVariant::Neutral)
                .on_press(|s: &mut State| {
                    s.m1630_details = false;
                    s.prefs_open_page(Page::Calibration);
                })
                .build(k)
                .key("m1630-open-calibration"),
        ));
        card(None, rows).key("details-general")
    } else if tab == maint_tab {
        col()
            .w_full()
            .gap(10.0)
            .key("details-maintenance")
            .children(maintenance(s, k))
    } else {
        driver_card(s, k)
    };
    let footer = row()
        .w_full()
        .px(16.0)
        .py(12.0)
        .center_y()
        .child(el().grow(1.0))
        .child(
            Button::new("Done")
                .variant(ButtonVariant::Contrast)
                .on_press(|s: &mut State| s.m1630_details = false)
                .build(k)
                .key("m1630-done"),
        );
    sheet(
        k,
        layer,
        "m1630-details",
        head,
        &tabs,
        tab,
        |s: &mut State, i| s.set_details_tab(Kind::M1630, i),
        body,
        300.0,
        footer,
        |s: &mut State| s.m1630_details = false,
    );
}

/// The USB ports dialog (Windows): the per-port drivers, opened from the
/// USB driver card's Ports….
fn ports_dialog(s: &State, k: &Kit, layer: &mut Vec<El>) {
    if !s.prefs.ports_open {
        return;
    }
    Dialog::new("prefs-usb-ports", "USB ports")
        .description("A driver per USB port: move the cable to pick OpenDTF or Colorbox.")
        .width(720.0)
        .fit()
        .body_padded(true)
        .open(true)
        .on_close(|s: &mut State| s.prefs.ports_open = false)
        .child(crate::view_usb_ports::card_el(s, k))
        .footer(
            row().w_full().px(16.0).py(12.0).justify_end().child(
                Button::new("Done")
                    .variant(ButtonVariant::Contrast)
                    .on_press(|s: &mut State| s.prefs.ports_open = false)
                    .build(k)
                    .key("prefs-usb-ports-done"),
            ),
        )
        .build(k, layer);
}

/// Dialogs that open over Settings.
pub fn sub_dialogs(s: &State, k: &Kit, layer: &mut Vec<El>) {
    if !s.prefs.open {
        return;
    }
    m1630_sheet(s, k, layer);
    profile_change_dialog(s, k, layer);
    ports_dialog(s, k, layer);
    sys_edit_dialog(s, k, layer);
    sys_driver_all_dialog(s, k, layer);
    crate::view_escp::add_sheet(s, k, layer);
    crate::view_escp::details(s, k, layer);
}

/// A system printer's state as a word and its color.
pub(crate) fn sys_state_look(
    st: opendtf_rip::sysprint::os::PrinterState,
) -> (&'static str, rune::Color) {
    use opendtf_rip::sysprint::os::PrinterState as P;
    match st {
        P::Ready => ("Ready", green()),
        P::Printing => ("Printing", accent()),
        P::NoPaper => ("No paper", amber()),
        P::Off => ("Off", muted()),
        P::Attention => ("Needs attention", error_text()),
        P::Unknown => ("Unknown", muted()),
    }
}

/// "Letter · 300 dpi", plus "· mirrored" when on.
pub(crate) fn sys_summary(p: &crate::sysprint::SysPrinter) -> String {
    let paper = p.paper();
    let paper = match paper {
        opendtf_protocol::paper::Paper::Custom { .. } => paper.label(),
        _ => paper
            .label()
            .split(" (")
            .next()
            .unwrap_or_default()
            .to_string(),
    };
    format!(
        "{paper} · {} dpi{}",
        p.dpi,
        if p.mirror { " · mirrored" } else { "" }
    )
}

/// Settings › Printers: printers on this computer, one row
/// each, Add a printer… and Edit….
fn printers_page(s: &State, k: &Kit) -> Vec<El> {
    use crate::sysprint::MAX_PRINTERS;
    let added = s.sys_printers();
    let add = Button::new("Add a printer…")
        .variant(ButtonVariant::Contrast)
        .disabled(
            added.len() >= MAX_PRINTERS && s.escp_printers().len() >= crate::escp_ui::MAX_ESCP,
        )
        .on_press(|s: &mut State| s.open_add_printer())
        .build(k)
        .key("prefs-sys-add");
    // The page header already says what the page is for; an empty page
    // says it once more, next to the button.
    let help = Button::new("?")
        .variant(ButtonVariant::Ghost)
        .control_size(ControlSize::Small)
        .on_press(|s: &mut State, tx: &mut Tx| {
            if tx.open_url(GUIDE_PRINTERS).is_err() {
                s.message = Some(format!("Couldn't open the browser: {GUIDE_PRINTERS}"));
            }
        })
        .build(k)
        .label("Help: Printers")
        .key("prefs-help-printers");
    let mut head = row()
        .w_full()
        .gap(12.0)
        .center_y()
        .child(
            text(if added.is_empty() {
                "Add any printer on this computer to print sheets on it at 100%. For example, an \
                 Epson with sublimation ink: turn Mirror on."
            } else {
                ""
            })
            .font(CAPTION)
            .color(muted())
            .grow(1.0)
            .shrink()
            .min_w(0.0)
            .wrap(),
        )
        .child(help)
        .child(add);
    head = head.key("prefs-sys-head");
    let mut out = vec![head];
    // The Add a printer sheet lists the computer's printers itself.
    if s.sys.add_open && s.escp.add.is_none() {
        let mut rows = Vec::new();
        match s.sys_listed() {
            None => rows.push(card_note("Looking for this computer's printers…")),
            Some(Err(e)) => rows.push(card_note(format!("Couldn't list the printers: {e}"))),
            Some(Ok(list)) => {
                let free: Vec<_> = list
                    .iter()
                    .filter(|p| added.iter().all(|a| a.name != p.name))
                    .collect();
                if free.is_empty() {
                    rows.push(card_note(if list.is_empty() {
                        "This computer has no printers set up yet. Add it in the system's printer \
                         settings first."
                    } else {
                        "Every printer on this computer is added."
                    }));
                }
                for p in free {
                    let name = p.name.clone();
                    rows.push(setting(
                        &p.description,
                        sys_state_look(p.state).0,
                        Button::new("Add")
                            .variant(ButtonVariant::Neutral)
                            .on_press(move |s: &mut State| s.add_sys_printer(&name))
                            .build(k),
                    ));
                }
            }
        }
        out.push(card(Some(card_title("Printers on this computer")), rows).key("prefs-sys-list"));
    }
    // DTF: the M1630 (with the printer tools on); Details… opens its page.
    if s.printer_tools() {
        let (dot, state) = crate::view::link_chip(s);
        out.push(
            card(
                Some(card_title("DTF")),
                vec![
                    row()
                        .key("prefs-dtf-row")
                        .w_full()
                        .px(14.0)
                        .py(10.0)
                        .gap(12.0)
                        .center_y()
                        .child(el().size(10.0, 10.0).radius(5.0).fill(c(dot)))
                        .child(
                            col()
                                .grow(1.0)
                                .shrink()
                                .min_w(0.0)
                                .gap(3.0)
                                .child(text(s.printer_name()).font(BODY).color(txt()))
                                .child(text(format!("USB · {state}")).font(CAPTION).color(muted())),
                        )
                        .child(
                            Button::new("Details…")
                                .variant(ButtonVariant::Neutral)
                                .on_press(|s: &mut State| s.m1630_details = true)
                                .build(k)
                                .key("prefs-dtf-details"),
                        ),
                ],
            )
            .key("prefs-dtf-card"),
        );
    }
    out.extend(crate::view_escp::printers_group(s, k));
    if !added.is_empty() {
        let rows = added
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let (word, col_) = sys_state_look(s.sys_state(&p.name));
                row()
                    .key(format!("prefs-sys-row-{i}"))
                    .w_full()
                    .px(14.0)
                    .py(10.0)
                    .gap(12.0)
                    .center_y()
                    .child(el().size(10.0, 10.0).radius(5.0).fill(col_))
                    .child(
                        col()
                            .grow(1.0)
                            .shrink()
                            .min_w(0.0)
                            .gap(3.0)
                            .child(text(p.display_name()).font(BODY).color(txt()))
                            .child(text(sys_summary(p)).font(CAPTION).color(muted())),
                    )
                    .child(text(word).font(CAPTION).color(col_))
                    .child(
                        Button::new("Details…")
                            .variant(ButtonVariant::Neutral)
                            .on_press(move |s: &mut State| s.open_sys_details(i))
                            .build(k)
                            .key(format!("prefs-sys-edit-{i}")),
                    )
            })
            .collect();
        out.push(card(Some(card_title("On this computer")), rows).key("prefs-sys-card"));
    }
    out
}

fn sys_toggle(s: &mut State, key: &'static str) {
    s.sys.select = if s.sys.select == Some(key) {
        None
    } else {
        Some(key)
    };
}

/// Edit…: one printer's paper, margins, resolution, color profile, mirror
/// and split pages; Remove printer.
fn sys_edit_dialog(s: &State, k: &Kit, layer: &mut Vec<El>) {
    use crate::sysprint::MARGINS_IN;
    use opendtf_protocol::paper::Paper;
    let Some(i) = s.prefs.sys_edit else {
        return;
    };
    let Some(p) = s.sys_printers().get(i) else {
        return;
    };
    let mut pops = Vec::new();
    let papers: Vec<String> = Paper::PRESETS.iter().map(|p| p.label()).collect();
    let margins: Vec<String> = MARGINS_IN
        .iter()
        .map(|m| crate::sysprint::margin_name(*m))
        .collect();
    let dpis: Vec<String> = opendtf_protocol::printers::SYSTEM_DPI
        .iter()
        .map(|d| format!("{d} dpi"))
        .collect();
    let select = |key: &'static str, label: &str, names: &[String], cur: String| {
        Select::new(key, names)
            .label(label.to_string())
            .appearance(SelectAppearance::Field)
            .width(SELECT_W)
            .current(Some(cur.as_str()))
            .open(s.sys.select == Some(key))
            .on_toggle(move |s: &mut State| sys_toggle(s, key))
            .on_close(|s: &mut State| s.sys.select = None)
    };
    let paper = select("sys-edit-paper", "Paper", &papers, p.paper().label())
        .on_choose(move |s: &mut State, v: &str, _| {
            if let Some(pp) = Paper::PRESETS.iter().find(|p| p.label() == v) {
                s.edit_sys_printer(i, |q| q.paper = pp.key());
            }
        })
        .build(k, &mut pops);
    let margin = select(
        "sys-edit-margin",
        "Margins",
        &margins,
        crate::sysprint::margin_name(p.margin_in),
    )
    .on_choose(move |s: &mut State, v: &str, _| {
        if let Some(m) = MARGINS_IN
            .iter()
            .find(|m| crate::sysprint::margin_name(**m) == v)
        {
            s.edit_sys_printer(i, |q| q.margin_in = *m);
        }
    })
    .build(k, &mut pops);
    let dpi = select(
        "sys-edit-dpi",
        "Resolution",
        &dpis,
        format!("{} dpi", p.dpi),
    )
    .on_choose(move |s: &mut State, v: &str, _| {
        if let Some(d) = opendtf_protocol::printers::SYSTEM_DPI
            .iter()
            .find(|d| format!("{d} dpi") == v)
        {
            s.edit_sys_printer(i, |q| q.dpi = *d);
        }
    })
    .build(k, &mut pops);
    let icc_name = p
        .icc
        .as_ref()
        .and_then(|f| f.file_name())
        .map(|f| f.to_string_lossy().to_string());
    let icc = row()
        .gap(8.0)
        .center_y()
        .child(value_text(
            icc_name.clone().unwrap_or_else(|| "None (sRGB)".into()),
        ))
        .child(
            Button::new("Choose…")
                .variant(ButtonVariant::Neutral)
                .on_press(move |s: &mut State, tx: &mut Tx| s.choose_sys_icc(i, tx))
                .build(k)
                .key("sys-edit-icc"),
        )
        .children(icc_name.is_some().then(|| {
            Button::new("Clear")
                .variant(ButtonVariant::Ghost)
                .on_press(move |s: &mut State| s.edit_sys_printer(i, |q| q.icc = None))
                .build(k)
        }));
    let (word, col_) = sys_state_look(s.sys_state(&p.name));
    let mirror = switch(
        k,
        "sys-edit-mirror",
        "Mirror",
        p.mirror,
        move |s: &mut State| s.edit_sys_printer(i, |q| q.mirror = !q.mirror),
    );
    let split = switch(
        k,
        "sys-edit-tile",
        "Split pages",
        p.tile,
        move |s: &mut State| s.edit_sys_printer(i, |q| q.tile = !q.tile),
    );
    use crate::view_details::{Head, Kind, head_line, muted_line, sheet};
    const TABS: [&str; 2] = ["Page & color", "Printer driver"];
    let tab = s.details_tab(Kind::Computer, TABS.len());
    let size_note = "Print a size test prints a 100 mm square with 10 mm marks: measure it, it \
                     should be 100 mm both ways.";
    let body = if tab == 1 {
        let driver = driver_group(s, k, i, p, &mut pops);
        let has = driver.is_some();
        col()
            .w_full()
            .gap(8.0)
            .key("details-driver")
            .children(driver)
            .child(muted_line(
                "details-driver-note",
                &if has {
                    size_note.to_string()
                } else {
                    format!(
                        "In the printer's own settings, turn color adjustment off and choose \
                         high quality once. {size_note}"
                    )
                },
            ))
    } else {
        card(
            None,
            vec![
                setting(
                    "Paper",
                    &format!("Margins {}.", crate::sysprint::margin_name(p.margin_in)),
                    paper,
                ),
                setting("Margins", "The edge the printer can't print.", margin),
                setting("Resolution", "300 dpi suits most prints.", dpi),
                setting("Mirror", "On for sublimation and transfer paper.", mirror),
                setting("Split pages", "For sheets bigger than the paper.", split),
                setting("Color profile", "", icc),
            ],
        )
        .key("details-page")
    };
    let footer = row()
        .w_full()
        .px(16.0)
        .py(12.0)
        .gap(8.0)
        .center_y()
        .child(
            Button::new("Remove printer")
                .variant(ButtonVariant::Danger)
                .on_press(move |s: &mut State| {
                    s.close_sys_details();
                    s.remove_sys_printer(i);
                })
                .build(k)
                .key("sys-edit-remove"),
        )
        .child(el().grow(1.0))
        .child(
            Button::new("Print a size test")
                .variant(ButtonVariant::Neutral)
                .disabled(s.sys.sending)
                .on_press(move |s: &mut State| s.sys_size_test(i))
                .build(k)
                .key("sys-edit-size-test"),
        )
        .child(
            Button::new("Done")
                .variant(ButtonVariant::Contrast)
                .on_press(|s: &mut State| s.close_sys_details())
                .build(k)
                .key("sys-edit-done"),
        );
    let warn = match s.sys_state(&p.name) {
        opendtf_rip::sysprint::os::PrinterState::NoPaper => {
            Some("The printer says it's out of paper. Load paper first.".to_string())
        }
        opendtf_rip::sysprint::os::PrinterState::Attention => {
            Some("The printer needs attention: check its screen.".to_string())
        }
        _ => None,
    };
    let head = Head {
        name: p.display_name().to_string(),
        badge: None,
        change: None,
        state: word.to_string(),
        state_color: col_,
        warn,
        line: head_line(&[], &["On this computer".to_string(), sys_summary(p)]),
        note: None,
    };
    sheet(
        k,
        layer,
        "sys-edit",
        head,
        &TABS,
        tab,
        |s: &mut State, i| s.set_details_tab(Kind::Computer, i),
        body,
        330.0,
        footer,
        |s: &mut State| s.close_sys_details(),
    );
    layer.extend(pops);
}

/// A driver setting's select, with the driver's names.
fn driver_select(
    s: &State,
    k: &Kit,
    i: usize,
    p: &crate::sysprint::SysPrinter,
    o: &opendtf_rip::sysprint::driver::DriverOption,
    pops: &mut Vec<El>,
) -> El {
    let key = o.key.clone();
    let open_key = o.key.clone();
    let shut = |s: &mut State| s.sys.driver_select = None;
    Select::options(
        format!("sys-driver-{}", o.key),
        o.choices
            .iter()
            .map(|c| SelectOption::new(c.value.clone(), c.label.clone())),
    )
    .label(o.label.clone())
    .appearance(SelectAppearance::Field)
    .width(SELECT_W)
    .current(o.value(&p.driver))
    .open(s.sys.driver_select.as_deref() == Some(o.key.as_str()))
    .on_toggle(move |s: &mut State| {
        s.sys.select = None;
        s.sys.driver_select = if s.sys.driver_select.as_deref() == Some(open_key.as_str()) {
            None
        } else {
            Some(open_key.clone())
        };
    })
    .on_close(shut)
    .on_choose(move |s: &mut State, v: &str, _| s.set_sys_driver(i, &key, v))
    .build(k, pops)
}

/// Details…: PRINTER DRIVER, the driver's own settings by its names: paper
/// type, quality and color adjustment first, then Show all… (CUPS) or the
/// driver's own window (Windows). `None` until they're read.
fn driver_group(
    s: &State,
    k: &Kit,
    i: usize,
    p: &crate::sysprint::SysPrinter,
    pops: &mut Vec<El>,
) -> Option<El> {
    use opendtf_rip::sysprint::driver::Role;
    let title = |right: &str| {
        row()
            .w_full()
            .center_y()
            .child(card_title("Printer driver"))
            .child(text(right.to_string()).font(CAPTION).color(muted()))
    };
    let d = match s.sys_driver(&p.name)? {
        Ok(d) => d,
        Err(e) => {
            return Some(
                card(
                    Some(title("")),
                    vec![card_note(format!(
                        "Couldn't read the driver's settings: {e}"
                    ))],
                )
                .key("sys-driver"),
            );
        }
    };
    let mut rows = Vec::new();
    for r in Role::ALL {
        let Some(o) = d.role(r) else {
            continue;
        };
        let help = match r {
            Role::ColorAdjust => "Off when you use a color profile.",
            _ => "",
        };
        rows.push(setting(r.label(), help, driver_select(s, k, i, p, o, pops)));
    }
    if d.windows {
        let saved = !p.devmode.is_empty();
        let open = row()
            .gap(8.0)
            .center_y()
            .children(saved.then(|| {
                Button::new("Clear")
                    .variant(ButtonVariant::Ghost)
                    .on_press(move |s: &mut State| s.edit_sys_printer(i, |q| q.set_devmode(None)))
                    .build(k)
                    .key("sys-driver-clear")
            }))
            .child(
                Button::new("Open…")
                    .variant(ButtonVariant::Neutral)
                    .disabled(s.sys.driver_window.is_some())
                    .on_press(move |s: &mut State| s.open_sys_driver_window(i))
                    .build(k)
                    .key("sys-driver-open"),
            );
        rows.push(setting(
            "Driver settings",
            "Opens the driver's own window; OpenDTF keeps your choices.",
            open,
        ));
        rows.push(card_note(
            "Windows drivers keep color adjustment and other extras in their own window, so              OpenDTF opens it and remembers what you set there.",
        ));
    } else if d.driverless {
        rows.push(card_note(
            "For full control, add the printer with its maker's driver.",
        ));
    } else {
        let n = d.others().count();
        if n > 0 {
            rows.push(setting(
                "All driver settings",
                &format!("{n} more, as the driver names them."),
                Button::new("Show all…")
                    .variant(ButtonVariant::Neutral)
                    .on_press(|s: &mut State| {
                        s.sys.select = None;
                        s.sys.driver_select = None;
                        s.sys.driver_all = true;
                    })
                    .build(k)
                    .key("sys-driver-all"),
            ));
        }
    }
    if rows.is_empty() {
        return None;
    }
    Some(card(Some(title(&d.label)), rows).key("sys-driver"))
}

/// Show all…: every other driver setting, by the driver's names.
fn sys_driver_all_dialog(s: &State, k: &Kit, layer: &mut Vec<El>) {
    if !s.sys.driver_all {
        return;
    }
    let Some(i) = s.prefs.sys_edit else {
        return;
    };
    let Some(p) = s.sys_printers().get(i) else {
        return;
    };
    let Some(Ok(d)) = s.sys_driver(&p.name) else {
        return;
    };
    let mut pops = Vec::new();
    let rows: Vec<El> = d
        .others()
        .map(|o| setting(&o.label, "", driver_select(s, k, i, p, o, &mut pops)))
        .collect();
    let close = |s: &mut State| {
        s.sys.driver_select = None;
        s.sys.driver_all = false;
    };
    let footer = row()
        .w_full()
        .px(16.0)
        .py(12.0)
        .gap(8.0)
        .center_y()
        .child(
            text("Saved for this printer and sent with every print.".to_string())
                .font(CAPTION)
                .color(muted())
                .grow(1.0)
                .shrink()
                .min_w(0.0),
        )
        .child(
            Button::new("Done")
                .variant(ButtonVariant::Contrast)
                .on_press(close)
                .build(k)
                .key("sys-driver-all-done"),
        );
    Dialog::new("sys-driver-all-dialog", "All driver settings")
        .description(format!("{} · {}", p.display_name(), d.label))
        .width(560.0)
        .height(620.0)
        .body_padded(true)
        .body_scrollable(true)
        .open(true)
        .on_close(close)
        .child(card(None, rows).key("sys-driver-all-list"))
        .footer(footer)
        .build(k, layer);
    layer.extend(pops);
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
    let title = help_title(k, "USB driver", GUIDE_DRIVER).child(badge("Windows only", muted()));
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
        "One at a time: OpenDTF (WinUSB) or Colorbox (Lancelot).",
        row()
            .gap(12.0)
            .center_y()
            .child(value_text(now).key("prefs-driver-now"))
            .children(driver::available().then(|| {
                ghost(k, "Check again", "prefs-driver-refresh", |_: &mut State| {
                    driver::refresh()
                })
            })),
    )];
    if !driver::available() {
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
        && driver::available()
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
    rows.push(setting(
        "USB ports",
        "Advanced: a driver per USB port, for shops running both apps.",
        Button::new("Ports…")
            .variant(ButtonVariant::Neutral)
            .on_press(|s: &mut State| s.prefs.ports_open = true)
            .build(k)
            .key("prefs-usb-ports-open"),
    ));
    card(Some(title), rows).key("prefs-driver-card")
}

fn calibration(s: &State, k: &Kit) -> Vec<El> {
    use opendtf_protocol::motion::DEFAULT_MAX_TRAVEL;
    use opendtf_protocol::pass::PrintSpeed;
    use opendtf_protocol::profile::PrinterProfile;
    let (profile, err) = PrinterProfile::load_for(s.printer_model().key());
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
        "How far the carriage can go; Preflight stops prints that go further.",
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
            "Where printing begins; printable width {}.",
            s.fmt_len(s.usable_at(s.prefs.prefs.margin_mm, profile.max_travel))
        ),
        field(s, k, F_MARGIN, "Print start from home", "mm", false),
    )
    .key("prefs-start-margin");
    // Feed calibration: ±1 % on the profile's feed scale, in printer.toml.
    let adj = profile.feed_adjust;
    let feed_step = |title: &'static str, d: i32, key: &'static str| {
        let m = opendtf_protocol::weave::FEED_ADJUST_MAX;
        let next = (adj + d).clamp(-m, m);
        let mut b = Button::new(title).variant(ButtonVariant::Ghost);
        if next == adj {
            b = b.disabled(true);
        } else {
            b = b.on_press(move |s: &mut State| s.set_feed_adjust(next));
        }
        b.build(k).key(key)
    };
    let feed_row = setting(
        "Feed calibration",
        "Print a design of known height and measure it: if 200 mm prints as 199 mm, set +0.50 %.",
        row()
            .gap(10.0)
            .center_y()
            .children((adj != 0).then(|| {
                LinkButton::new("Reset")
                    .on_press(|s: &mut State| s.set_feed_adjust(0))
                    .build(k)
                    .key("prefs-feed-reset")
            }))
            .child(
                row()
                    .gap(2.0)
                    .center_y()
                    .border(1.0, c(0x3a3f4a))
                    .radius(8.0)
                    .child(feed_step("−", -5, "feed-minus"))
                    .child(
                        row().w(64.0).center().child(
                            text(format!("{:+.2} %", adj as f64 / 100.0))
                                .font(crate::view_kit::NUM)
                                .color(txt())
                                .key("feed-value"),
                        ),
                    )
                    .child(feed_step("+", 5, "feed-plus")),
            ),
    )
    .key("prefs-feed");
    // Film edge to print start: the film guard, tenths of a mm on the
    // profile's, in printer.toml.
    let fe = profile.film_edge_adjust;
    let fe_step = |title: &'static str, d: i32, key: &'static str| {
        let m = opendtf_protocol::profile::FILM_EDGE_ADJUST_MAX;
        let next = (fe + d).clamp(-m, m);
        let mut b = Button::new(title).variant(ButtonVariant::Ghost);
        if next == fe {
            b = b.disabled(true);
        } else {
            b = b.on_press(move |s: &mut State| s.set_film_edge_adjust(next));
        }
        b.build(k).key(key)
    };
    let (lo, hi) = opendtf_protocol::printers::FILM_EDGE_RANGE_MM;
    let guard = (s.printer_model().film_edge_mm() + fe as f32 / 10.0).clamp(lo, hi);
    let edge_row = setting(
        "Film edge to print start",
        "How far in from the film's home-side edge printing starts (the home-side film guard). The canvas shades it.",
        row()
            .gap(10.0)
            .center_y()
            .children((fe != 0).then(|| {
                LinkButton::new("Reset")
                    .on_press(|s: &mut State| s.set_film_edge_adjust(0))
                    .build(k)
                    .key("prefs-film-edge-reset")
            }))
            .child(
                row()
                    .gap(2.0)
                    .center_y()
                    .border(1.0, c(0x3a3f4a))
                    .radius(8.0)
                    .child(fe_step("−", -1, "film-edge-minus"))
                    .child(
                        row().w(64.0).center().child(
                            text(format!("{guard:.1} mm"))
                                .font(crate::view_kit::NUM)
                                .color(txt())
                                .key("film-edge-value"),
                        ),
                    )
                    .child(fe_step("+", 1, "film-edge-plus")),
            ),
    )
    .key("prefs-film-edge");
    // Far-side film guard: tenths of a mm on the profile's, in printer.toml.
    let fg = profile.far_guard_adjust;
    let base = s.printer_model().far_guard_mm();
    let far_now = (base + fg as f32 / 10.0).clamp(lo, hi);
    let fg_step = |title: &'static str, d: i32, key: &'static str| {
        let m = opendtf_protocol::profile::FAR_GUARD_ADJUST_MAX;
        // The total stays within the hard limit.
        let next = (fg + d).clamp(-m, m).clamp(
            ((lo - base) * 10.0).round() as i32,
            ((hi - base) * 10.0).round() as i32,
        );
        let mut b = Button::new(title).variant(ButtonVariant::Ghost);
        if next == fg {
            b = b.disabled(true);
        } else {
            b = b.on_press(move |s: &mut State| s.set_far_guard_adjust(next));
        }
        b.build(k).key(key)
    };
    let far_row = setting(
        "Far-side film guard",
        "How much of the film's far edge the guard covers. The canvas shades it.",
        row()
            .gap(10.0)
            .center_y()
            .children((fg != 0).then(|| {
                LinkButton::new("Reset")
                    .on_press(|s: &mut State| s.set_far_guard_adjust(0))
                    .build(k)
                    .key("prefs-far-guard-reset")
            }))
            .children((far_now > 0.0).then(|| {
                LinkButton::new("None")
                    .on_press(move |s: &mut State| {
                        s.set_far_guard_adjust(-((base * 10.0).round() as i32))
                    })
                    .build(k)
                    .key("prefs-far-guard-none")
            }))
            .child(
                row()
                    .gap(2.0)
                    .center_y()
                    .border(1.0, c(0x3a3f4a))
                    .radius(8.0)
                    .child(fg_step("−", -1, "far-guard-minus"))
                    .child(
                        row().w(64.0).center().child(
                            text(format!("{far_now:.1} mm"))
                                .font(crate::view_kit::NUM)
                                .color(txt())
                                .key("far-guard-value"),
                        ),
                    )
                    .child(fg_step("+", 1, "far-guard-plus")),
            ),
    )
    .key("prefs-far-guard");
    let mut carriage = vec![travel_row, start_row, edge_row, far_row, feed_row];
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
                "Choke (inside the color) or spread (outside); per sheet in White.",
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
    use crate::print::CLEAN_EVERY_CHOICES;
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
    .w(CONTROL_W);
    let frac = if every == 0 {
        0.0
    } else {
        (since as f32 / every as f32).clamp(0.0, 1.0)
    };
    let progress = el()
        .w(60.0)
        .h(6.0)
        .radius(3.0)
        .fill(well())
        .child(el().w(60.0 * frac).h(6.0).radius(3.0).fill(accent()));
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
                "Printed passes, across jobs; Colorbox uses 800.",
                seg,
            ),
            setting(
                "Passes since last clean",
                "At a safe point; the film never moves. Any head cleaning resets it.",
                row()
                    .gap(10.0)
                    .center_y()
                    .child(progress)
                    .child(value_text(count).key("prefs-passes-since"))
                    .child(ghost(k, "Reset", "prefs-clean-reset", |s: &mut State| {
                        s.set_prefs(|p| p.passes_since_clean = 0)
                    })),
            ),
        ],
    );
    // Nozzle check, Head cleaning, Power flush and Load ink are on the
    // Printer menu (the same confirmations), so Settings holds settings.
    vec![auto.key("maint-card-auto")]
}

/// Settings › Maintenance: scheduled maintenance, its history, and what keeps
/// it running (keep-awake, the day's first-connect offer).
fn schedule(s: &State, k: &Kit, layer: &mut Vec<El>) -> Vec<El> {
    let offer = s.prefs.prefs.daily_offer;
    let awake = s.prefs.prefs.keep_awake;
    // Under SCHEDULED MAINTENANCE, with the schedule list.
    let daily = vec![
        setting(
            "Keep this computer awake for schedules",
            "From 30 minutes before a run until it's done; plug in on battery power.",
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
            "On a day with no print or maintenance yet, OpenDTF asks (about 2 minutes).",
            switch(
                k,
                "prefs-daily-offer",
                "Offer Full maintenance on the day's first connect",
                offer,
                move |s: &mut State| s.set_prefs(|p| p.daily_offer = !offer),
            ),
        ),
    ];
    let mut cards: Vec<El> = crate::view_sched::cards(s, k, layer, daily)
        .into_iter()
        .enumerate()
        .map(|(i, c)| c.key(format!("maint-card-sched-{i}")))
        .collect();
    cards.push(crate::view_sched::history(s, k).key("maint-card-history"));
    cards
}

/// Settings › Maintenance: white ink stirring and circulation, then the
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
            "Takes effect right away.",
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
            "Next run one full interval after a change.",
        )
    };
    let key = if stir { "stir" } else { "circulation" };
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
    // One help line: what it does and the timing now (the Lancelot default,
    // or the default it differs from); errors in red in its place.
    let hint = if !errors.is_empty() {
        text(errors.join(" ")).font(CAPTION).color(error_text())
    } else if changed {
        text(format!(
            "Lancelot default: {d_run} s every {}",
            fmt_minutes(d_every)
        ))
        .font(CAPTION)
        .color(muted())
    } else {
        // When a change applies is in the guide's White ink section.
        let _ = note;
        text(sub.to_string()).font(CAPTION).color(muted())
    };

    let changed_el = changed.then(|| {
        row()
            .gap(8.0)
            .center_y()
            .child(badge("Changed", txt()).key(format!("prefs-white-{key}-changed")))
            .child(
                LinkButton::new("Reset")
                    .on_press(move |s: &mut State| s.reset_white_card(stir))
                    .build(k)
                    .key(format!("prefs-white-{key}-reset")),
            )
    });
    row()
        .key(format!("prefs-white-{key}"))
        .w_full()
        .px(14.0)
        .py(9.0)
        .min_h(44.0)
        .gap(12.0)
        .center_y()
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(3.0)
                .child(
                    text(title.to_string())
                        .font(BODY)
                        .color(txt())
                        .key(format!("prefs-white-{key}-summary"))
                        .label(format!("{verb} for {run} s, every {}", fmt_minutes(every))),
                )
                .child(hint.w_full().wrap().key(format!("prefs-white-{key}-hint"))),
        )
        .children(changed_el)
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
        ))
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
        .child(col().grow(1.0).shrink().min_w(0.0).gap(6.0).child(para(
            "Paused while OpenDTF prints, cleans or moves. Run times 10 to 120 s; \
                     intervals 1 min to 24 h. Both run only while the printer is on.",
        )));
    let kick = s.prefs.prefs.white_kick;
    // A printer whose profile keeps the circulation off only stirs.
    let circulates = s.printer_model().white_circulation();
    let kick_title = if circulates {
        "Stir and circulate after start-up"
    } else {
        "Stir after start-up"
    };
    let kick_row = setting(
        kick_title,
        "Once, right after the printer is ready; needs its White Ink switches on.",
        switch(
            k,
            "prefs-white-kick",
            kick_title,
            kick,
            move |s: &mut State| s.set_prefs(|p| p.white_kick = !kick),
        ),
    );
    vec![
        card(
            Some(help_title(k, "White ink", GUIDE_WHITE_INK)),
            [white_card(s, k, true)]
                .into_iter()
                .chain(circulates.then(|| white_card(s, k, false)))
                .chain([kick_row, status_row.px(14.0).py(9.0)])
                .collect(),
        ),
        info,
    ]
}

fn panel_page(s: &State, k: &Kit) -> Vec<El> {
    let p = &s.prefs.prefs;
    vec![card(
        Some(help_title(k, "Front panel", GUIDE_PANEL)),
        vec![
            setting(
                "Keep the printer's panel on the ready screen",
                "Its keys move the carriage and film; RETURN then ENTER cancels a print.",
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
                    "Hold it to cut the film where it is; needs the panel setting above.",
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
        Some(card_title("Your costs")),
        vec![
            col()
                .w_full()
                .px(14.0)
                .py(12.0)
                .child(crate::view_project::prices_body(s, k)),
            card_note("For the cost estimates in the status bar and the print dialog."),
        ],
    )]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes what every Settings page shows (texts, labels, keys, top to
    /// bottom) to `$OPENDTF_INVENTORY`: the no-loss inventory.
    #[test]
    #[ignore]
    fn dump_settings_inventory() {
        let Some(out) = std::env::var_os("OPENDTF_INVENTORY") else {
            return;
        };
        let mut s = State::default();
        s.sys.fake = Some(crate::sysprint::fake_printers());
        s.prefs.prefs.sys_printers = vec![crate::sysprint::SysPrinter::new("EPSON_ET_2800_Series")];
        s.prefs.prefs.maint_schedule_on = true;
        s.open_prefs();
        let mut rt = app(s);
        let mut text = String::new();
        for p in Page::ALL {
            rt.state.prefs.query = rune::TextEdit::new("");
            rt.state.prefs_open_page(p);
            settle(&mut rt);
            text.push_str(&format!("\n## {} ({})\n\n", p.title(), p.group()));
            let mut els: Vec<_> = rt
                .elements()
                .into_iter()
                .filter(|e| !e.exiting && e.path.contains("prefs-body"))
                .filter(|e| e.text.is_some() || e.key.is_some() || e.label.is_some())
                .collect();
            els.sort_by(|a, b| {
                (a.rect[1], a.rect[0])
                    .partial_cmp(&(b.rect[1], b.rect[0]))
                    .unwrap()
            });
            let mut last = String::new();
            for e in els {
                let line = format!(
                    "- {}{}{}{}",
                    e.role,
                    e.text
                        .as_ref()
                        .map(|t| format!(" \"{t}\""))
                        .unwrap_or_default(),
                    e.label
                        .as_ref()
                        .filter(|l| Some(*l) != e.text.as_ref())
                        .map(|l| format!(" [{l}]"))
                        .unwrap_or_default(),
                    e.key
                        .as_ref()
                        .map(|k| format!(" `{k}`"))
                        .unwrap_or_default(),
                );
                if line != last {
                    text.push_str(&line);
                    text.push('\n');
                    last = line;
                }
            }
        }
        std::fs::write(out, text).unwrap();
    }

    #[test]
    fn search_filters_pages_by_title_and_keywords() {
        assert_eq!(prefs::pages_for("", true).len(), Page::ALL.len());
        assert_eq!(
            prefs::pages_for("power flush", true),
            vec![Page::Maintenance]
        );
        // Ink & waste and Schedule live on Maintenance now.
        assert_eq!(prefs::pages_for("waste", true), vec![Page::Maintenance]);
        assert_eq!(prefs::pages_for("awake", true), vec![Page::Maintenance]);
        assert!(prefs::pages_for("stir", true).contains(&Page::Maintenance));
        assert!(prefs::pages_for("schedule", true).contains(&Page::Maintenance));
        assert_eq!(prefs::pages_for("ALIGN", true), vec![Page::Calibration]);
        assert!(prefs::pages_for("driver", true).contains(&Page::Connection));
        // Appearance lives on General now.
        assert!(prefs::pages_for("theme", true).contains(&Page::General));
        assert!(prefs::pages_for("printer", true).contains(&Page::Connection));
        assert!(prefs::pages_for("zzzz nothing", true).is_empty());
    }

    /// No loss: every control the Settings pages had before the revamp
    /// (keys and accessible labels from settings-inventory-before.md) is on
    /// one of the ten pages now, or on the Printer menu.
    #[test]
    fn every_old_control_is_still_reachable() {
        const KEYS: &[&str] = &[
            "bidi-high-minus",
            "bidi-high-plus",
            "bidi-low-minus",
            "bidi-low-plus",
            "bidi-medium-minus",
            "bidi-medium-plus",
            "clean-every",
            "clean-every-0",
            "clean-every-1",
            "clean-every-2",
            "clean-every-3",
            "manual-cutter",
            "prefs-align-test-0",
            "prefs-align-test-1",
            "prefs-align-test-2",
            "prefs-apply",
            "prefs-auto-install",
            "prefs-autosave-trigger",
            "prefs-check-now",
            "prefs-check-updates",
            "prefs-choke-test",
            "prefs-clean-reset",
            "prefs-daily-offer",
            "prefs-fast-startup",
            "prefs-field-3",
            "prefs-field-4",
            "prefs-field-5",
            "prefs-field-6",
            "prefs-help-printer-profile",
            "prefs-help-printers",
            "prefs-help-start-up",
            "prefs-hot-choose",
            "prefs-hot-move",
            "prefs-hot-on",
            "prefs-keep-alive",
            "prefs-keep-awake",
            "prefs-open-last",
            "prefs-printer-tools",
            "prefs-profile-change",
            "prefs-profile-details",
            "prefs-roll-trigger",
            "prefs-rulers",
            "prefs-settings-folder",
            "prefs-sys-add",
            "prefs-sys-edit-0",
            "prefs-travel-measure",
            "prefs-update-releases",
            "prefs-white-0",
            "prefs-white-1",
            "prefs-white-2",
            "prefs-white-3",
            "prefs-white-kick",
            "prefs-white-reset",
            "price-0",
            "price-6",
            "pricing-field-0",
            "pricing-field-10",
            "pricing-field-3",
            "pricing-field-4",
            "pricing-field-5",
            "pricing-field-6",
            "pricing-field-7",
            "pricing-field-8",
            "pricing-field-9",
            "pricing-mode",
            "pricing-mode-0",
            "pricing-mode-1",
            "pricing-mode-2",
            "pricing-round",
            "pricing-round-0",
            "pricing-round-1",
            "pricing-round-2",
            "pricing-status",
            "sched-add",
            "sched-edit-0",
            "sched-on",
            "sched-on-0",
            "sched-run-0",
            "shirt-add-group",
            "shirt-add-size-0",
            "shirt-add-size-1",
            "shirt-group-name-0",
            "shirt-group-name-1",
            "shirt-group-remove-0",
            "shirt-group-remove-1",
            "shirt-name-0-0",
            "shirt-name-0-1",
            "shirt-name-0-2",
            "shirt-name-0-3",
            "shirt-name-0-4",
            "shirt-name-0-5",
            "shirt-name-0-6",
            "shirt-name-1-0",
            "shirt-name-1-1",
            "shirt-name-1-2",
            "shirt-name-1-3",
            "shirt-name-1-4",
            "shirt-remove-0-0",
            "shirt-remove-0-1",
            "shirt-remove-0-2",
            "shirt-remove-0-3",
            "shirt-remove-0-4",
            "shirt-remove-0-5",
            "shirt-remove-0-6",
            "shirt-remove-1-0",
            "shirt-remove-1-1",
            "shirt-remove-1-2",
            "shirt-remove-1-3",
            "shirt-remove-1-4",
            "shirt-reset",
        ];
        // "Edit…" is "Details…" now.
        const LABELS: &[&str] = &[
            "−",
            "+",
            "+ Add group",
            "+ Add schedule",
            "+ Add size",
            "$0.05",
            "$0.25",
            "$1.00",
            "1600",
            "400",
            "800",
            "Add a printer…",
            "Adult 2X Max height, inches",
            "Adult 2X Max width, inches",
            "Adult 3X Max height, inches",
            "Adult 3X Max width, inches",
            "Adult 4X Max height, inches",
            "Adult 4X Max width, inches",
            "Adult L Max height, inches",
            "Adult L Max width, inches",
            "Adult M Max height, inches",
            "Adult M Max width, inches",
            "Adult S Max height, inches",
            "Adult S Max width, inches",
            "Adult XL Max height, inches",
            "Adult XL Max width, inches",
            "All release notes",
            "Apply",
            "Autosave",
            "Blank shirt price",
            "Change…",
            "Check for updates",
            "Check now",
            "Choose…",
            "Circulation interval",
            "Circulation run time",
            "Dark",
            "Details…",
            "Details…",
            "Fast head start-up",
            "Film",
            "Gap",
            "Grid spacing",
            "Help: Printer profile",
            "Help: Printers",
            "Help: Start-up",
            "High",
            "I print on a Lancelot M1630 or M1630 Pro",
            "Inches",
            "Ink",
            "Install updates automatically",
            "Keep the printer's panel on the ready screen",
            "Keep this computer awake for schedules",
            "Light",
            "Low",
            "Manual cutter (Film Cutting Switch)",
            "Markup on cost",
            "Measure…",
            "Medium",
            "Millimeters",
            "Minimum price",
            "Move processed files",
            "Nest onto one sheet",
            "Off",
            "Offer Full maintenance on the day's first connect",
            "One sheet per file",
            "Open the last project on launch",
            "Per inch of film",
            "Per sq in",
            "Pressing price",
            "Price each ink separately",
            "Price per square inch",
            "Print start from home",
            "Print test…",
            "Remove Adult 2X",
            "Remove Adult 3X",
            "Remove Adult 4X",
            "Remove Adult L",
            "Remove Adult M",
            "Remove Adult S",
            "Remove Adult XL",
            "Remove the Adult group",
            "Remove the Youth group",
            "Remove Youth L",
            "Remove Youth M",
            "Remove Youth S",
            "Remove Youth XL",
            "Remove Youth XS",
            "Reset",
            "Reset to defaults",
            "Reset to Lancelot defaults",
            "Roll",
            "Roll width",
            "Run now",
            "Scheduled maintenance",
            "Sheet",
            "Show in Finder",
            "Show prices in the status bar",
            "Show rulers",
            "Stir and circulate after start-up",
            "Stir interval",
            "Stir run time",
            "Subdivisions",
            "System",
            "This schedule",
            "Tier 1 discount",
            "Tier 2 discount",
            "Tier 2 starts at",
            "Tier 3 discount",
            "Tier 3 starts at",
            "Watch a hot folder",
            "Youth L Max height, inches",
            "Youth L Max width, inches",
            "Youth M Max height, inches",
            "Youth M Max width, inches",
            "Youth S Max height, inches",
            "Youth S Max width, inches",
            "Youth XL Max height, inches",
            "Youth XL Max width, inches",
            "Youth XS Max height, inches",
            "Youth XS Max width, inches",
        ];
        let mut s = State::default();
        s.sys.fake = Some(crate::sysprint::fake_printers());
        s.prefs.prefs.sys_printers = vec![crate::sysprint::SysPrinter::new("EPSON_ET_2800_Series")];
        s.prefs.prefs.maint_schedule_on = true;
        s.open_prefs();
        let mut rt = app(s);
        let mut keys = std::collections::HashSet::new();
        let mut words = std::collections::HashSet::new();
        for p in Page::ALL {
            rt.state.prefs_open_page(p);
            settle(&mut rt);
            for e in rt.elements().into_iter().filter(|e| !e.exiting) {
                if !e.path.contains("prefs-body") {
                    continue;
                }
                keys.extend(e.key);
                words.extend(e.label);
                words.extend(e.text);
                words.extend(e.accessible_name);
            }
        }
        for k in KEYS {
            assert!(keys.contains(*k), "control `{k}` has no home in Settings");
        }
        for l in LABELS {
            assert!(words.contains(*l), "control {l:?} has no home in Settings");
        }
        // The actions that left Settings are on the Printer menu.
        let ids: Vec<String> = crate::menus::items(&rt.state, false)
            .iter()
            .map(|i| i.item_id().to_string())
            .collect();
        for id in [
            "printer-nozzle",
            "printer-clean",
            "printer-power-flush",
            "printer-load-ink",
            "printer-waste-emptied",
        ] {
            assert!(ids.iter().any(|i| i == id), "{id} on the Printer menu");
        }
    }

    /// The old page names (and a setting from each) still find their page.
    #[test]
    fn search_finds_every_old_page_name() {
        for p in Page::EVERY {
            let hits = prefs::pages_for(p.old_title(), true);
            assert!(
                hits.contains(&p.canonical()),
                "{:?} finds {:?}, not {:?}",
                p.old_title(),
                hits,
                p.canonical()
            );
        }
        for (word, on) in [
            ("Schedule", Page::Maintenance),
            ("Pricing", Page::Costs),
            ("Panel & cutter", Page::Connection),
            ("Appearance", Page::General),
            ("Shirt sizes", Page::Media),
            ("Printer tools", Page::General),
            ("Connection", Page::Connection),
            ("Ink & waste", Page::Maintenance),
            ("theme", Page::General),
            ("film cutting switch", Page::Connection),
            ("waste ink bottle", Page::Maintenance),
            ("quantity discounts", Page::Costs),
            ("stirring", Page::Maintenance),
        ] {
            assert!(prefs::pages_for(word, true).contains(&on), "{word}");
        }
    }

    #[test]
    fn printers_is_in_the_sidebar_even_with_printer_tools_off() {
        let on = prefs::pages_for("", true);
        let i = on.iter().position(|p| *p == Page::Printers).unwrap();
        assert_eq!(
            on[i + 1],
            Page::Connection,
            "first of Printers, then the M1630"
        );
        assert_eq!(Page::Connection.title(), "M1630");
        let off = prefs::pages_for("", false);
        assert!(off.contains(&Page::Printers));
        assert!(!off.contains(&Page::Connection));
        assert_eq!(Page::Printers.group(), "Printers");
    }

    #[test]
    fn search_finds_the_printers_page() {
        for q in [
            "printer",
            "epson",
            "sublimation",
            "paper",
            "ICC",
            "color profile",
        ] {
            assert!(prefs::pages_for(q, true).contains(&Page::Printers), "{q}");
            assert!(prefs::pages_for(q, false).contains(&Page::Printers), "{q}");
        }
        assert!(prefs::pages_for("printer", true).contains(&Page::Connection));
    }

    fn app(s: State) -> rune::Runtime<State> {
        let mut rt = rune::Runtime::new(
            s,
            crate::view::view,
            (1440.0, 900.0),
            rune::Env::new(true, 1.0),
        );
        settle(&mut rt);
        rt
    }

    fn settle(rt: &mut rune::Runtime<State>) {
        rt.invalidate();
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
    }

    fn has(rt: &rune::Runtime<State>, key: &str) -> bool {
        rt.elements()
            .into_iter()
            .any(|e| !e.exiting && e.key.as_deref() == Some(key))
    }

    fn click(rt: &mut rune::Runtime<State>, key: &str) {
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

    #[test]
    fn connection_is_compact_and_ports_open_in_a_dialog() {
        let mut s = State::default();
        s.open_prefs();
        s.prefs.page = Page::Connection;
        let mut rt = app(s);
        for k in [
            "prefs-status-card",
            "prefs-model-card",
            "prefs-startup-card",
        ] {
            assert!(has(&rt, k), "{k}");
        }
        assert!(
            !has(&rt, "prefs-sys-add"),
            "printers moved to their own page"
        );
        // Change… opens the profile list with Load a profile file….
        click(&mut rt, "prefs-profile-change");
        assert!(rt.state.prefs.profile_change_open);
        assert!(has(&rt, "prefs-profile-load"));
        click(&mut rt, "prefs-profile-done");
        assert!(!rt.state.prefs.profile_change_open);
        // The USB ports dialog shows the per-port card.
        rt.state.prefs.ports_open = true;
        settle(&mut rt);
        assert!(has(&rt, "prefs-usb-ports-done"));
        assert!(has(&rt, "usb-ports-on"));
        click(&mut rt, "prefs-usb-ports-done");
        assert!(!rt.state.prefs.ports_open);
    }

    #[test]
    fn the_edit_dialog_saves_each_change() {
        let mut s = State::default();
        s.sys.fake = Some(crate::sysprint::fake_printers());
        s.prefs.prefs.sys_printers = vec![crate::sysprint::SysPrinter::new("EPSON_ET_2800_Series")];
        s.open_prefs();
        s.prefs.page = Page::Printers;
        let dir = std::env::temp_dir().join(format!("opendtf-sysedit-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        s.project.dir = Some(dir.clone());
        let mut rt = app(s);
        assert!(has(&rt, "prefs-sys-row-0"));
        click(&mut rt, "prefs-sys-edit-0");
        assert_eq!(rt.state.prefs.sys_edit, Some(0));
        click(&mut rt, "sys-edit-mirror");
        click(&mut rt, "sys-edit-tile");
        let saved = prefs::Prefs::load(&dir);
        assert!(
            saved.sys_printers[0].mirror && saved.sys_printers[0].tile,
            "saved at once"
        );
        click(&mut rt, "sys-edit-done");
        assert_eq!(rt.state.prefs.sys_edit, None);
        click(&mut rt, "prefs-sys-edit-0");
        click(&mut rt, "sys-edit-remove");
        assert!(rt.state.sys_printers().is_empty());
        assert!(prefs::Prefs::load(&dir).sys_printers.is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn details_show_the_driver_settings_and_show_all() {
        let mut s = State::default();
        s.sys.fake = Some(crate::sysprint::fake_printers());
        s.prefs.prefs.sys_printers = vec![crate::sysprint::SysPrinter::new("EPSON_ET_2800_Series")];
        s.open_prefs();
        s.prefs.page = Page::Printers;
        let dir = std::env::temp_dir().join(format!("opendtf-sysdrv-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        s.project.dir = Some(dir.clone());
        // The driver's settings are on Details… › Printer driver.
        s.set_details_tab(crate::view_details::Kind::Computer, 1);
        let mut rt = app(s);
        click(&mut rt, "prefs-sys-edit-0");
        assert!(!has(&rt, "sys-driver"), "nothing until the driver is read");
        rt.state.sys.drivers.insert(
            "EPSON_ET_2800_Series".into(),
            Ok(crate::sysprint::fake_epson_driver()),
        );
        settle(&mut rt);
        for k in [
            "sys-driver",
            "sys-driver-EPIJ_Medi-trigger",
            "sys-driver-EPIJ_Qual-trigger",
            "sys-driver-EPIJ_CMat-trigger",
            "sys-driver-all",
        ] {
            assert!(has(&rt, k), "{k}");
        }
        assert!(
            !has(&rt, "sys-driver-EPIJ_Hori-trigger"),
            "the driver's mirror is hidden"
        );
        assert!(
            !has(&rt, "sys-driver-EPIJ_Gamm-trigger"),
            "behind Show all…"
        );
        click(&mut rt, "sys-driver-all");
        assert!(rt.state.sys.driver_all);
        assert!(has(&rt, "sys-driver-EPIJ_Gamm-trigger"));
        assert!(
            !has(&rt, "sys-driver-MediaType-trigger"),
            "a twin, set with Paper type"
        );
        rt.state.set_sys_driver(0, "EPIJ_Gamm", "1");
        rt.state.set_sys_driver(0, "EPIJ_Medi", "13");
        let saved = prefs::Prefs::load(&dir);
        let d = &saved.sys_printers[0].driver;
        assert_eq!(d.get("EPIJ_Gamm").map(String::as_str), Some("1"));
        assert_eq!(d.get("MediaType").map(String::as_str), Some("13"));
        assert_eq!(d.len(), 3, "only changes: {d:?}");
        click(&mut rt, "sys-driver-all-done");
        assert!(!rt.state.sys.driver_all);
        click(&mut rt, "sys-edit-done");
        assert_eq!(rt.state.prefs.sys_edit, None);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn windows_details_offer_the_drivers_own_window() {
        let mut s = State::default();
        s.sys.fake = Some(crate::sysprint::fake_printers());
        s.prefs.prefs.sys_printers = vec![crate::sysprint::SysPrinter::new("EPSON_ET_2800_Series")];
        s.open_prefs();
        s.prefs.page = Page::Printers;
        s.prefs.sys_edit = Some(0);
        s.set_details_tab(crate::view_details::Kind::Computer, 1);
        s.sys.drivers.insert(
            "EPSON_ET_2800_Series".into(),
            Ok(crate::sysprint::fake_windows_driver()),
        );
        let mut rt = app(s);
        assert!(has(&rt, "sys-driver-dmMediaType-trigger"));
        assert!(has(&rt, "sys-driver-dmPrintQuality-trigger"));
        assert!(has(&rt, "sys-driver-open"));
        assert!(
            !has(&rt, "sys-driver-all"),
            "the rest is in the driver's window"
        );
        assert!(!has(&rt, "sys-driver-clear"), "nothing saved yet");
        // Tests never open a real window.
        click(&mut rt, "sys-driver-open");
        assert!(rt.state.sys.driver_window.is_none());
    }

    #[test]
    fn the_print_dialog_warns_when_the_driver_adjusts_color_too() {
        let mut s = State::default();
        s.sys.fake = Some(crate::sysprint::fake_printers());
        let mut p = crate::sysprint::SysPrinter::new("EPSON_ET_2800_Series");
        p.icc = Some("/nonexistent/epson-matte.icc".into());
        s.prefs.prefs.sys_printers = vec![p];
        s.sys.drivers.insert(
            "EPSON_ET_2800_Series".into(),
            Ok(crate::sysprint::fake_epson_driver()),
        );
        s.items.push(crate::Item::new(
            "a",
            image::RgbaImage::from_pixel(100, 100, image::Rgba([30, 120, 220, 255])),
            25.0,
        ));
        crate::scenes::render_all_now(&mut s);
        s.sheet_printer = Some("EPSON_ET_2800_Series".into());
        s.request_print();
        // The queue's default is Off (No Color Adjustment): no warning.
        assert!(!s.sys_driver_adjusts_color("EPSON_ET_2800_Series"));
        let mut rt = app(s);
        assert!(has(&rt, "print-go"));
        assert!(!has(&rt, "print-driver-color"));
        rt.state.set_sys_driver(0, "EPIJ_CMat", "0");
        settle(&mut rt);
        assert!(has(&rt, "print-driver-color"), "Manual Settings is on");
        // Without a color profile the driver's color is the color.
        rt.state.prefs.prefs.sys_printers[0].icc = None;
        assert!(!rt.state.sys_driver_adjusts_color("EPSON_ET_2800_Series"));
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
        assert_eq!(Page::General.step(&all, 1), Page::Updates);
        assert_eq!(Page::General.step(&all, -1), Page::General);
        assert_eq!(Page::Maintenance.step(&all, 1), Page::Costs);
        assert_eq!(Page::Costs.step(&all, 1), Page::Costs);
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
            // Maintenance holds what Schedule and Ink & waste had; the Run
            // now actions moved to the Printer menu. Links to the old pages
            // land on Maintenance.
            let all: &[&str] = &[
                "maint-card-auto",
                "maint-card-sched-0",
                "maint-card-history",
                "prefs-keep-awake",
                "prefs-daily-offer",
                "prefs-white-stir",
                "prefs-white-kick",
                "maint-card-waste",
            ];
            let cases: [(Page, &[&str], &[&str]); 3] = [
                (Page::Maintenance, all, &["maint-card-now"]),
                (Page::Schedule, all, &["maint-card-now"]),
                (Page::InkWaste, all, &["maint-card-now"]),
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
            // Run now's actions are on the Printer menu, as before.
            let s = State::default();
            let ids: Vec<String> = crate::menus::items(&s, false)
                .iter()
                .map(|i| i.item_id().to_string())
                .collect();
            for id in [
                "printer-nozzle",
                "printer-clean",
                "printer-power-flush",
                "printer-load-ink",
                "printer-waste-emptied",
            ] {
                assert!(ids.iter().any(|i| i == id), "{id}");
            }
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
