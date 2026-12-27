//! Project UI: the unsaved-changes, relink and recovery dialogs, the status
//! bar's project and cost chips (with the prices popover), the Output
//! section's preset menu and the print dialog's cost rows.

use rune::tok::type_;
use rune::{Cursor, El, Tx, col, el, row, text};
use rune_kit::{
    Button, ButtonVariant, Dialog, Kit, NumberField, Placement, Popover, Switch, TextInput,
};

use crate::State;
use crate::cost::{self, Estimate, INKS};
use crate::presets::Naming;
use crate::print::Plan;
use crate::project::{self, After};
use crate::view::{c, kv, label, txt, value};

// ── dialogs ───────────────────────────────────────────────────────────

/// Whichever project dialog is up: recovery (at launch), relink (after an
/// open), or the unsaved-changes question.
pub fn dialogs(s: &State, k: &Kit, layer: &mut Vec<El>) {
    if s.project.recovery.is_some() {
        recovery_dialog(s, k, layer);
    } else if !s.project.relink.is_empty() {
        relink_dialog(s, k, layer);
    } else if s.project.prompt.is_some() {
        unsaved_dialog(s, k, layer);
    }
}

fn unsaved_dialog(s: &State, k: &Kit, layer: &mut Vec<El>) {
    let Some(after) = &s.project.prompt else {
        return;
    };
    let then = match after {
        After::New => "start a new project",
        After::Open | After::OpenPath(_) => "open another project",
        After::OpenJob(_) => "open the printed job",
        After::Close => "close the window",
        After::Quit => "quit",
        After::RestartToUpdate => "restart and install the update",
    };
    let footer = row()
        .w_full()
        .px(16.0)
        .py(12.0)
        .gap(8.0)
        .child(
            Button::new("Don't save")
                .variant(ButtonVariant::Ghost)
                .on_press(|s: &mut State, tx: &mut Tx| {
                    if let Some(a) = s.project.prompt.take() {
                        project::proceed(s, tx, a);
                    }
                })
                .build(k)
                .key("unsaved-discard"),
        )
        .child(el().grow(1.0))
        .child(
            Button::new("Cancel")
                .variant(ButtonVariant::Ghost)
                .on_press(|s: &mut State| s.project.prompt = None)
                .build(k)
                .key("unsaved-cancel"),
        )
        .child(
            Button::new("Save")
                .variant(ButtonVariant::Contrast)
                .on_press(|s: &mut State, tx: &mut Tx| {
                    let a = s.project.prompt.take();
                    project::save_then(s, tx, a);
                })
                .build(k)
                .key("unsaved-save"),
        );
    Dialog::new(
        "unsaved",
        format!("Save changes to “{}”?", s.project_name()),
    )
    .description(format!(
        "You have unsaved changes. Save them before you {then}?"
    ))
    .width(440.0)
    .fit()
    .body_padded(true)
    .open(true)
    .on_close(|s: &mut State| s.project.prompt = None)
    .child(
        label(format!(
            "{} {} on the sheet. Projects keep the layout, edits and settings; \
             prints are always made fresh.",
            s.items.len(),
            if s.items.len() == 1 { "item" } else { "items" }
        ))
        .w_full()
        .wrap(),
    )
    .footer(footer)
    .build(k, layer);
}

fn relink_dialog(s: &State, k: &Kit, layer: &mut Vec<El>) {
    let n = s.project.relink.len();
    let mut list = col().w_full().gap(6.0);
    for m in s.project.relink.iter().take(8) {
        let was = m
            .item
            .path
            .as_ref()
            .map(|p| p.display().to_string())
            .or_else(|| m.item.relative_path.clone())
            .unwrap_or_else(|| "no file".into());
        list = list.child(
            col()
                .w_full()
                .gap(1.0)
                .padding(8.0)
                .radius(6.0)
                .fill(c(0x1d2027))
                .child(value(m.item.file_name()))
                .child(label(was).w_full().max_lines(1)),
        );
    }
    if n > 8 {
        list = list.child(label(format!("…and {} more", n - 8)));
    }
    let footer = row()
        .w_full()
        .px(16.0)
        .py(12.0)
        .gap(8.0)
        .child(
            Button::new(if n == 1 {
                "Remove item"
            } else {
                "Remove items"
            })
            .variant(ButtonVariant::Ghost)
            .help("Open the project without them")
            .on_press(|s: &mut State| s.drop_missing())
            .build(k)
            .key("relink-remove"),
        )
        .child(el().grow(1.0))
        .child(
            Button::new("Search folder…")
                .variant(ButtonVariant::Contrast)
                .help("Find the images by file name in a folder and its subfolders")
                .on_press(|_: &mut State, tx: &mut Tx| project::relink_dialog(tx))
                .build(k)
                .key("relink-search"),
        );
    Dialog::new(
        "relink",
        if n == 1 {
            "1 image is missing".to_string()
        } else {
            format!("{n} images are missing")
        },
    )
    .description(
        "Their files were moved or renamed. Pick a folder to look in: OpenDTF finds them by name.",
    )
    .width(500.0)
    .fit()
    .body_padded(true)
    .open(true)
    .child(
        col()
            .w_full()
            .gap(10.0)
            .child(list)
            .children(s.project.relink_note.as_ref().map(|t| {
                text(t.clone())
                    .font(type_::LABEL)
                    .color(c(0xe5b94e))
                    .w_full()
                    .wrap()
            })),
    )
    .footer(footer)
    .build(k, layer);
}

fn ago(t: std::time::SystemTime) -> String {
    let secs = t.elapsed().map(|d| d.as_secs()).unwrap_or(0);
    match secs {
        0..=59 => "under a minute ago".into(),
        60..=3599 => format!("{} min ago", secs / 60),
        3600..=86_399 => format!("{} h ago", secs / 3600),
        _ => format!("{} days ago", secs / 86_400),
    }
}

fn recovery_dialog(s: &State, k: &Kit, layer: &mut Vec<El>) {
    let Some(r) = &s.project.recovery else {
        return;
    };
    let name = r
        .file
        .recovered_from
        .as_ref()
        .and_then(|p| p.file_stem())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Untitled".into());
    let items = r.file.items.len();
    let footer = row()
        .w_full()
        .px(16.0)
        .py(12.0)
        .gap(8.0)
        .justify_end()
        .child(
            Button::new("Discard")
                .variant(ButtonVariant::Ghost)
                .on_press(|s: &mut State| s.discard_recovery())
                .build(k)
                .key("recovery-discard"),
        )
        .child(
            Button::new("Restore")
                .variant(ButtonVariant::Contrast)
                .on_press(|s: &mut State| s.restore_recovery())
                .build(k)
                .key("recovery-restore"),
        );
    Dialog::new("recovery", "Restore unsaved work?")
        .description("OpenDTF didn't quit normally last time.")
        .width(440.0)
        .fit()
        .body_padded(true)
        .open(true)
        .child(
            col()
                .w_full()
                .gap(8.0)
                .child(kv("Project", name))
                .child(kv(
                    "Items",
                    format!("{items} {}", if items == 1 { "item" } else { "items" }),
                ))
                .children(r.saved_at.map(|t| kv("Autosaved", ago(t)))),
        )
        .footer(footer)
        .build(k, layer);
}

// ── status bar ────────────────────────────────────────────────────────

/// The project's name, "• edited" while there are unsaved changes.
pub fn project_chip(s: &State) -> El {
    let dirty = s.dirty_shown();
    row()
        .key("project-chip")
        .gap(6.0)
        .center_y()
        .child(value(s.project_name()))
        .children(dirty.then(|| {
            text("• edited")
                .font(type_::LABEL)
                .color(c(0xe5b94e))
                .key("project-edited")
        }))
}

/// "≈ 4.2 ml · 0.31 m · 2 min · $0.87": opens the estimate and prices.
/// The estimate chip; `compact` (a narrow status bar) shows the cost only.
/// Its popover starts with the sheet's size and item count.
pub fn cost_chip(s: &State, k: &Kit, layer: &mut Vec<El>, compact: bool) -> El {
    let e = s.sheet_estimate();
    let cost = e.cost(&s.prices);
    let summary = if s.items.is_empty() {
        "No estimate".to_string()
    } else if compact {
        if s.shows_prices() {
            s.money(s.sheet_quote().total())
        } else {
            s.prices.money(cost.total)
        }
    } else {
        let mut t = format!(
            "≈ {} · {:.2} m · {} · {}",
            cost::fmt_ml(e.ink_total_ml()),
            e.film_mm / 1000.0,
            cost::fmt_secs(e.secs),
            s.prices.money(cost.total)
        );
        // Your price, once pricing is set up (Settings › Costs & pricing).
        if s.shows_prices() {
            t += &format!(" · {}", s.money(s.sheet_quote().total()));
        }
        t
    };
    let trigger = row()
        .key("cost-chip")
        .role("button")
        .label("Cost estimate and prices")
        .focusable(true)
        .gap(6.0)
        .px(8.0)
        .py(3.0)
        .radius(6.0)
        .center_y()
        .fill(if s.cost_open {
            c(0x23304a)
        } else {
            c(0x1d2027)
        })
        .hover(c(0x23272f))
        .cursor(Cursor::Pointer)
        .child(text(summary).font(type_::LABEL).color(txt()).max_lines(1))
        .on_press(|s: &mut State| s.cost_open = !s.cost_open);
    Popover::new("cost-menu")
        .trigger(trigger)
        .placement(Placement::TopEnd)
        .width(320.0)
        .child(
            col()
                .w_full()
                .child(
                    label(sheet_size(s))
                        .key("cost-sheet-size")
                        .px(12.0)
                        .pt(10.0),
                )
                .child(if s.shows_prices() && !s.items.is_empty() {
                    crate::view_pricing::popover_body(s, k)
                } else {
                    cost_body(s, k, &e)
                }),
        )
        .open(s.cost_open)
        .on_close(|s: &mut State| s.cost_open = false)
        .build(k, layer)
}

/// "Roll 13 in × 40.09 in · 19 items" (it was in the status bar).
pub fn sheet_size(s: &State) -> String {
    format!(
        "{} {} × {} · {} {}",
        if s.media.kind == crate::media::MediaKind::Sheet {
            "Sheet"
        } else {
            "Roll"
        },
        s.fmt_len(s.roll_mm),
        s.fmt_len(s.length_mm()),
        s.items.len(),
        if s.items.len() == 1 { "item" } else { "items" }
    )
}

/// Ink per channel, film, time and cost lines for an estimate.
fn estimate_rows(s: &State, e: &Estimate, with_time: bool) -> El {
    let cost = e.cost(&s.prices);
    // Three decimals for small sheets, so a channel never reads 0.00 with ink.
    let dec = if e.ink_ml.iter().cloned().fold(0.0, f64::max) < 0.1 {
        3
    } else {
        2
    };
    col()
        .w_full()
        .gap(6.0)
        .child(kv("Ink", cost::fmt_ml(e.ink_total_ml())))
        .child(
            label(
                (0..5)
                    .map(|i| format!("{} {:.*}", INKS[i], dec, e.ink_ml[i]))
                    .collect::<Vec<_>>()
                    .join(" · ")
                    + " ml",
            )
            .w_full(),
        )
        .child(kv(
            "Film",
            format!(
                "{:.2} m × {:.0} mm · {:.3} m²",
                e.film_mm / 1000.0,
                e.film_width_mm,
                e.film_m2()
            ),
        ))
        .children(with_time.then(|| {
            kv(
                "Time",
                format!("≈ {} · {} passes", cost::fmt_secs(e.secs), e.passes),
            )
        }))
        .child(kv(
            "Cost per print",
            format!(
                "{} ink + {} film = {}",
                s.prices.money(cost.ink),
                s.prices.money(cost.film),
                s.prices.money(cost.total)
            ),
        ))
}

fn price_field(s: &State, k: &Kit, i: usize, name: &str, suffix: &str) -> El {
    NumberField::new(&s.price_fields[i])
        .label(name.to_string())
        .prefix(name.to_string())
        .suffix(suffix.to_string())
        .range(0.0..=100_000.0)
        .step(1.0)
        .decimals(2)
        .on_edit(move |s: &mut State| &mut s.price_fields[i])
        .on_commit(move |s: &mut State, v| s.commit_price(i, v))
        .build(k)
        .key(format!("price-{i}"))
        .w_full()
}

/// The price editor: one ink price or one per channel, and film. In the
/// cost popover and Preferences → Costs.
pub fn prices_body(s: &State, k: &Kit) -> El {
    let per_l = format!("{}/L", s.prices.currency);
    let per_m = format!("{}/m", s.prices.currency);
    let mut prices = col()
        .w_full()
        .gap(8.0)
        .child(text("Prices").font(type_::TITLE).color(txt()))
        .child(
            Switch::new(s.prices.per_channel)
                .label("Price each ink separately")
                .on_toggle(|s: &mut State| {
                    s.prices.per_channel = !s.prices.per_channel;
                    s.save_prices();
                })
                .build(k),
        );
    if s.prices.per_channel {
        for (i, name) in INKS.iter().enumerate() {
            prices = prices.child(price_field(s, k, i + 1, name, &per_l));
        }
    } else {
        prices = prices.child(price_field(s, k, 0, "Ink", &per_l));
    }
    prices.child(price_field(s, k, 6, "Film", &per_m))
}

fn cost_body(s: &State, k: &Kit, e: &Estimate) -> El {
    col()
        .w_full()
        .gap(12.0)
        .padding(4.0)
        .child(text("This sheet").font(type_::TITLE).color(txt()))
        .child(estimate_rows(s, e, true))
        .child(
            label("From the previews (≈). The print dialog counts every drop of the real job.")
                .w_full()
                .wrap(),
        )
        .child(el().w_full().h(1.0).fill(c(0x262a33)))
        .child(prices_body(s, k))
        .child(
            Button::new("Prices in Settings…")
                .variant(ButtonVariant::Ghost)
                .on_press(|s: &mut State| {
                    s.cost_open = false;
                    s.open_prefs();
                    s.prefs_open_page(crate::prefs::Page::Costs);
                })
                .build(k)
                .key("cost-settings"),
        )
}

// ── print dialog ──────────────────────────────────────────────────────

/// Ink, film and cost for a prepared sheet (drops counted in the job).
pub fn plan_cost_rows(s: &State, p: &Plan) -> El {
    estimate_rows(s, &Estimate::from_plan(p, s.roll_mm), false).key("plan-cost")
}

// ── presets ───────────────────────────────────────────────────────────

fn menu_row(key: String, name: String, right: &str, enabled: bool) -> El {
    row()
        .key(key)
        .role("menuitem")
        .label(name.clone())
        .focusable(enabled)
        .w_full()
        .px(10.0)
        .py(6.0)
        .radius(6.0)
        .center_y()
        .hover(if enabled { c(0x23272f) } else { c(0x17191e) })
        .cursor(if enabled {
            Cursor::Pointer
        } else {
            Cursor::Default
        })
        .child(
            text(name)
                .font(type_::LABEL)
                .color(if enabled { txt() } else { c(0x5d636e) })
                .grow(1.0),
        )
        .child(label(right.to_string()))
}

/// The Output section's "Preset: …" menu: pick a preset, save the current
/// settings as one, rename or delete the user's own.
pub fn preset_menu(s: &State, k: &Kit, layer: &mut Vec<El>) -> El {
    let current = s.current_preset();
    let trigger =
        crate::view_kit::select_button("preset-trigger", &s.preset_label(), s.presets.menu)
            .help("Ink, white, color and output settings, saved by name".to_string())
            .on_press(|s: &mut State| {
                s.presets.menu = !s.presets.menu;
                s.presets.naming = None;
            });
    let body = match s.presets.naming {
        Some(n) => naming_body(s, k, n),
        None => {
            let mut list = col().w_full().gap(1.0);
            for (i, p) in s.presets.list.iter().enumerate() {
                list = list.child(
                    menu_row(
                        format!("preset-{i}"),
                        p.name.clone(),
                        if current == Some(i) { "✓" } else { "" },
                        true,
                    )
                    .on_press(move |s: &mut State| s.apply_preset(i)),
                );
            }
            let own = current.filter(|&i| !s.presets.list[i].builtin);
            let mut rename = menu_row("preset-rename".into(), "Rename…".into(), "", own.is_some());
            let mut delete = menu_row("preset-delete".into(), "Delete".into(), "", own.is_some());
            if let Some(i) = own {
                rename = rename.on_press(move |s: &mut State| s.start_naming(Naming::Rename(i)));
                delete = delete.on_press(move |s: &mut State| {
                    if let Err(e) = s.delete_preset(i) {
                        s.presets.error = Some(e);
                    }
                });
            }
            list.child(el().w_full().h(1.0).fill(c(0x262a33)).my(4.0))
                .child(
                    menu_row("preset-save".into(), "Save as preset…".into(), "", true)
                        .on_press(|s: &mut State| s.start_naming(Naming::New)),
                )
                .child(rename)
                .child(delete)
                .children(s.presets.error.as_ref().map(|e| {
                    text(e.clone())
                        .font(type_::LABEL)
                        .color(c(0xf06b6b))
                        .w_full()
                        .wrap()
                }))
        }
    };
    Popover::new("preset-menu")
        .trigger(trigger)
        .placement(Placement::BottomStart)
        .width(280.0)
        .child(body)
        .open(s.presets.menu)
        .on_close(|s: &mut State| {
            s.presets.menu = false;
            s.presets.naming = None;
        })
        .build(k, layer)
}

fn naming_body(s: &State, k: &Kit, n: Naming) -> El {
    let input = TextInput::new(&s.presets.name_edit)
        .placeholder("Preset name")
        .label("Preset name")
        .on_edit(|s: &mut State| &mut s.presets.name_edit)
        .on_action(|s: &mut State, _: &mut Tx| s.commit_preset_name())
        .width(None)
        .build(k)
        .w_full()
        .key("preset-name");
    col()
        .w_full()
        .gap(10.0)
        .padding(4.0)
        .child(
            text(match n {
                Naming::New => "Save current settings as",
                Naming::Rename(_) => "Rename preset",
            })
            .font(type_::TITLE)
            .color(txt()),
        )
        .child(input)
        .child(
            label("Ink, white, color and output settings. Not the layout.")
                .w_full()
                .wrap(),
        )
        .children(s.presets.error.as_ref().map(|e| {
            text(e.clone())
                .font(type_::LABEL)
                .color(c(0xf06b6b))
                .w_full()
                .wrap()
        }))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .justify_end()
                .child(
                    Button::new("Cancel")
                        .variant(ButtonVariant::Ghost)
                        .on_press(|s: &mut State| s.presets.naming = None)
                        .build(k),
                )
                .child(
                    Button::new("Save")
                        .variant(ButtonVariant::Contrast)
                        .on_press(|s: &mut State| s.commit_preset_name())
                        .build(k)
                        .key("preset-name-save"),
                ),
        )
}

/// "Embed images" for the open project (Output section).
pub fn embed_switch(s: &State, k: &Kit) -> El {
    crate::view_kit::switch_row(
        k,
        "embed",
        "Embed images",
        Some("The project opens anywhere, but the file is larger"),
        s.project.embed,
        |s: &mut State| s.project.embed = !s.project.embed,
    )
}
