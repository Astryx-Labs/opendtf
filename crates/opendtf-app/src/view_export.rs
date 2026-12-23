//! The File › Export… dialog: settings on the left, the preview and the
//! vendor check on the right. State and logic: `export.rs`.

use opendtf_rip::export::Format;
use rune::{El, SurfaceFit, Tx, col, el, row, text};
use rune_kit::{Button, ButtonVariant, Checkbox, ControlSize, Dialog, Kit, NumberField, Progress};

use crate::State;
use crate::export::{self, DPIS, ExportPrefs, Fix, GAP_NAMES, GAPS_IN, Mode, Sheet};
use crate::view::{c, muted, txt};
use crate::view_kit::{self, Segmented};

const WIDTH: f32 = 860.0;
const LEFT_W: f32 = 340.0;
const PREVIEW_H: f32 = 300.0;

fn row_of(name: &str, control: El) -> El {
    row()
        .w_full()
        .gap(10.0)
        .center_y()
        .child(
            row()
                .w(96.0)
                .child(text(name.to_string()).font(view_kit::BODY).color(muted())),
        )
        .child(col().grow(1.0).shrink().min_w(0.0).child(control))
}

fn settings(s: &State, k: &Kit, p: ExportPrefs) -> El {
    let has_sel = !s.selection.is_empty();
    let mode = Segmented::new(
        "export-mode",
        &["Selected design", "Gang sheet"],
        Some((p.mode == Mode::Gang) as usize),
        |s: &mut State, i| {
            s.set_export(|p| p.mode = if i == 1 { Mode::Gang } else { Mode::Design })
        },
    )
    .disabled(0, !has_sel)
    .help(0, "The selected design at its sheet size, with its edits")
    .help(
        1,
        "Every design on the sheet in one file, nested for the vendor's sheet width",
    );
    let format = Segmented::new(
        "export-format",
        &["PNG", "TIFF"],
        Some((p.format == Format::Tiff) as usize),
        |s: &mut State, i| {
            s.set_export(|p| p.format = if i == 1 { Format::Tiff } else { Format::Png })
        },
    )
    .help(0, "What most vendors ask for")
    .help(1, "LZW-compressed TIFF with an alpha channel");
    let dpi_names: Vec<String> = DPIS.iter().map(|d| format!("{d} dpi")).collect();
    let dpi_refs: Vec<&str> = dpi_names.iter().map(String::as_str).collect();
    let dpi = Segmented::new(
        "export-dpi",
        &dpi_refs,
        DPIS.iter().position(|d| *d == p.dpi()),
        |s: &mut State, i| s.set_export(|p| p.dpi = DPIS[i.min(2)]),
    )
    .help(0, "The DTF standard")
    .help(1, "Smaller files; only for designs that are already soft")
    .help(
        2,
        "For sharp text and fine halftones, if the vendor takes it",
    );
    let mut body = col().w(LEFT_W).gap(10.0).child(mode.build());
    match p.mode {
        Mode::Design => {
            body =
                body.child(view_kit::note(export::design_caption(s)).key("export-design-caption"));
            if s.export_indices().len() > 1 {
                body = body.child(
                    Checkbox::new(p.each_file)
                        .label("Every selected design as its own file")
                        .on_toggle(|s: &mut State| s.set_export(|p| p.each_file = !p.each_file))
                        .build(k)
                        .key("export-each"),
                );
            }
            body = body
                .child(view_kit::divider())
                .child(row_of("Format", format.build()))
                .child(row_of("Resolution", dpi.build()))
                .child(view_kit::note(
                    "RGB (sRGB) on a transparent background, halftones and knockouts baked in.",
                ));
        }
        Mode::Gang => {
            let sheets: Vec<&str> = Sheet::ALL.iter().map(|w| w.name()).collect();
            let sheet = Segmented::new(
                "export-sheet",
                &sheets,
                Sheet::ALL.iter().position(|w| *w == p.sheet),
                |s: &mut State, i| s.set_export(|p| p.sheet = Sheet::ALL[i.min(3)]),
            )
            .help(1, "The most common gang sheet width");
            let gap = Segmented::new(
                "export-gap",
                &GAP_NAMES,
                GAPS_IN
                    .iter()
                    .position(|g| (g * 25.4 - p.gap_mm).abs() < 0.05),
                |s: &mut State, i| s.set_export(|p| p.gap_mm = GAPS_IN[i.min(2)] * 25.4),
            )
            .help(1, "What most vendors ask for between designs");
            body = body
                .child(view_kit::note(format!(
                    "All {} designs on the sheet in one file, nested for this width. \
                     Your print sheet stays as it is.",
                    s.items.len()
                )))
                .child(row_of("Sheet width", sheet.build()));
            if p.sheet == Sheet::Custom {
                body = body.child(row_of(
                    "Custom width",
                    NumberField::new(&s.export.custom_field)
                        .label("Custom sheet width")
                        .suffix(s.unit())
                        .range(1.0..=3000.0)
                        .step(if s.inch { 0.5 } else { 10.0 })
                        .decimals(if s.inch { 2 } else { 0 })
                        .text_style(view_kit::BODY)
                        .height(view_kit::CONTROL_H)
                        .on_edit(|s: &mut State| &mut s.export.custom_field)
                        .on_commit(|s: &mut State, v| s.commit_export_width(v))
                        .build(k)
                        .w_full()
                        .key("export-custom"),
                ));
            }
            body = body
                .child(row_of("Spacing", gap.build()))
                .child(view_kit::divider())
                .child(row_of("Format", format.build()))
                .child(row_of("Resolution", dpi.build()))
                .child(row_of(
                    "Background",
                    Segmented::new(
                        "export-bg",
                        &["Transparent"],
                        Some(0),
                        |_: &mut State, _| {},
                    )
                    .build(),
                ))
                .child(view_kit::note(
                    "RGB (sRGB), halftones and knockouts baked in as they print. \
                     The vendor's RIP adds the white underbase.",
                ));
        }
    }
    body
}

fn preview(s: &State, p: ExportPrefs) -> El {
    let plan = s.export_plan();
    let mut frame = el()
        .key("export-preview")
        .role("img")
        .label("Preview of the exported file on a transparency checkerboard")
        .w_full()
        .h(PREVIEW_H)
        .radius(8.0)
        .clip_rounded(8.0)
        .fill(c(0x121419))
        .border(1.0, view_kit::line())
        .center();
    frame = match (&s.export.preview, plan) {
        (Some(px), Some(_)) => frame.child(
            el().w_full()
                .h_full()
                .padding(8.0)
                .child(el().w_full().h_full().pixels_fit(px, SurfaceFit::Fit)),
        ),
        _ => frame.child(view_kit::label("Preparing the preview…")),
    };
    let caption = match plan.and_then(|pl| pl.files.first().map(|f| (f, pl.files.len()))) {
        Some((f, n)) => {
            let (w, h) = f.px(p.dpi());
            let mut t = format!(
                "{} · {} × {} px",
                s.fmt_size(f.w_mm, f.h_mm),
                crate::thousands(w as u64),
                crate::thousands(h as u64)
            );
            if n > 1 {
                t = format!("1 of {n} files · {t}");
            }
            t
        }
        None => String::new(),
    };
    col().w_full().gap(6.0).child(frame).child(
        text(caption)
            .font(view_kit::NUM)
            .color(muted())
            .key("export-size"),
    )
}

fn checks(s: &State, k: &Kit) -> El {
    let lines = s.export_checks();
    let warn = lines.iter().filter(|l| l.ok == Some(false)).count();
    let busy = lines.iter().any(|l| l.ok.is_none());
    let head = if warn > 0 {
        format!(
            "VENDOR CHECK · {warn} {} TO LOOK AT",
            if warn == 1 { "THING" } else { "THINGS" }
        )
    } else if busy {
        "VENDOR CHECK · CHECKING".to_string()
    } else {
        "VENDOR CHECK · ALL CLEAR".to_string()
    };
    let mut card = col()
        .key("export-check")
        .w_full()
        .gap(8.0)
        .padding(12.0)
        .radius(8.0)
        .fill(c(0x1b1f27))
        .child(text(head).font(view_kit::GROUP).color(if warn > 0 {
            view_kit::warn_col()
        } else {
            muted()
        }));
    for (n, l) in lines.into_iter().enumerate() {
        let (mark, col_) = match l.ok {
            Some(true) => ("✓", c(0x4cc38a)),
            Some(false) => ("⚠", view_kit::warn_col()),
            None => ("·", muted()),
        };
        let mut body = col().grow(1.0).shrink().min_w(0.0).gap(2.0).child(
            text(l.text)
                .font(view_kit::BODY)
                .color(txt())
                .w_full()
                .wrap(),
        );
        if let Some(h) = l.hint {
            body = body.child(view_kit::note(h));
        }
        let mut line = row()
            .key(format!("export-check-{n}"))
            .w_full()
            .gap(8.0)
            .child(
                text(mark.to_string())
                    .font(view_kit::BODY)
                    .color(col_)
                    .w(14.0),
            )
            .child(body);
        if let Some(f) = l.fix {
            let name = match f {
                Fix::Upscale(_) => "Upscale…",
                Fix::SolidEdges => "Remove ghost pixels",
                Fix::RemoveBg(_) => "Remove background…",
            };
            line = line.child(
                Button::new(name.to_string())
                    .variant(ButtonVariant::Outline)
                    .control_size(ControlSize::Small)
                    .on_press(move |s: &mut State| s.export_fix(f))
                    .build(k)
                    .key(format!("export-fix-{n}")),
            );
        }
        card = card.child(line);
    }
    card.child(view_kit::note(
        "General guidance from common DTF vendor artwork requirements. \
         Check your vendor's own rules too.",
    ))
}

fn status(s: &State, k: &Kit) -> Option<El> {
    if let Some(r) = &s.export.running {
        return Some(
            row()
                .key("export-progress")
                .w_full()
                .gap(8.0)
                .center_y()
                .child(
                    col().grow(1.0).child(
                        Progress::new(Some(r.fraction()))
                            .label("Exporting")
                            .show_value()
                            .build(k),
                    ),
                )
                .child(
                    Button::new("Stop")
                        .variant(ButtonVariant::Ghost)
                        .on_press(|s: &mut State| s.cancel_export())
                        .build(k)
                        .key("export-stop"),
                ),
        );
    }
    match &s.export.done {
        Some(Ok(paths)) => {
            let first = paths.first().cloned()?;
            let what = if paths.len() == 1 {
                format!("Saved {}", first.display())
            } else {
                format!(
                    "Saved {} files in {}",
                    paths.len(),
                    first
                        .parent()
                        .map(|d| d.display().to_string())
                        .unwrap_or_default()
                )
            };
            Some(
                row()
                    .key("export-done")
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .child(
                        text(what)
                            .font(view_kit::BODY)
                            .color(c(0x4cc38a))
                            .grow(1.0)
                            .shrink()
                            .min_w(0.0)
                            .wrap(),
                    )
                    .child(
                        Button::new(export::reveal_label())
                            .variant(ButtonVariant::Outline)
                            .control_size(ControlSize::Small)
                            .on_press(move |_: &mut State| export::reveal(&first))
                            .build(k)
                            .key("export-reveal"),
                    ),
            )
        }
        Some(Err(e)) => Some(view_kit::warn(e.clone()).key("export-error")),
        None => None,
    }
}

pub fn dialog(s: &State, k: &Kit, layer: &mut Vec<El>) {
    if !s.export.open {
        return;
    }
    let p = s.export_prefs();
    let right = col()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .gap(12.0)
        .child(preview(s, p))
        .child(checks(s, k));
    let mut body = col().w_full().gap(12.0).child(
        row()
            .w_full()
            .gap(20.0)
            .child(settings(s, k, p))
            .child(right),
    );
    if let Some(st) = status(s, k) {
        body = body.child(st);
    }
    let warn = s.export_warnings();
    let ready = s.export_plan().is_some() && s.export.running.is_none();
    let footer = row()
        .w_full()
        .px(16.0)
        .py(12.0)
        .gap(8.0)
        .center_y()
        .child(
            text(s.export_summary())
                .font(view_kit::BODY)
                .color(muted())
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .max_lines(1)
                .key("export-summary"),
        )
        .child(
            Button::new("Cancel")
                .variant(ButtonVariant::Ghost)
                .on_press(|s: &mut State| s.close_export())
                .build(k)
                .key("export-cancel"),
        )
        .child(
            Button::new(if warn > 0 {
                "Export anyway"
            } else {
                "Export…"
            })
            .variant(ButtonVariant::Contrast)
            .disabled(!ready)
            .on_press(|s: &mut State, tx: &mut Tx| s.request_export(tx))
            .build(k)
            .key("export-go"),
        );
    Dialog::new("export", "Export")
        .description("Files for another printer, RIP or transfer vendor")
        .width(WIDTH)
        .fit()
        .body_padded(true)
        .open(true)
        .on_close(|s: &mut State| s.close_export())
        .child(body)
        .footer(footer)
        .build(k, layer);
}

/// The layers panel's right-click menu on a design.
pub fn item_menu(s: &State, k: &Kit, layer: &mut Vec<El>) {
    let Some((i, at)) = s.export.menu else {
        return;
    };
    if i >= s.items.len() {
        return;
    }
    rune_kit::context_menu("item-menu", el(), Some(at))
        .item(
            rune_kit::MenuItem::new("Export…")
                .key("item-menu-export")
                .shortcut(if cfg!(target_os = "macos") {
                    "⌘E"
                } else {
                    "Ctrl+E"
                })
                .on_select(move |s: &mut State| s.export_item(i)),
        )
        .item(
            rune_kit::MenuItem::new("Customer proof…")
                .key("item-menu-proof")
                .on_select(move |s: &mut State| s.open_proof_for(i)),
        )
        .item(
            rune_kit::MenuItem::new("Duplicate")
                .key("item-menu-duplicate")
                .on_select(move |s: &mut State| {
                    s.export.menu = None;
                    s.duplicate_selection();
                }),
        )
        .item(
            rune_kit::MenuItem::new("Delete")
                .key("item-menu-delete")
                .danger(true)
                .on_select(move |s: &mut State| {
                    s.export.menu = None;
                    s.remove_selection();
                }),
        )
        .on_close(|s: &mut State| s.export.menu = None)
        .build_overlay(k, layer);
}

#[cfg(test)]
mod tests {
    use crate::export::{ExportPrefs, Mode};
    use crate::{Item, State};
    use rune::{Env, Key, KeyEvent, Mods, Runtime};

    fn state() -> State {
        let mut s = State::default();
        // 600 px over 4 in: 150 dpi (a warning), on a white box (another).
        let img = image::RgbaImage::from_fn(600, 400, |x, y| {
            if (200..400).contains(&x) && (100..300).contains(&y) {
                image::Rgba([200, 40, 40, 255])
            } else {
                image::Rgba([252, 252, 252, 255])
            }
        });
        s.items.push(Item::new("logo.png", img, 101.6));
        let mut b = Item::new(
            "badge.png",
            image::RgbaImage::from_pixel(600, 600, image::Rgba([20, 90, 200, 255])),
            50.8,
        );
        b.x_mm = 120.0;
        s.items.push(b);
        crate::scenes::render_all_now(&mut s);
        s.prefs.prefs.export = ExportPrefs::default();
        s
    }

    fn has(rt: &Runtime<State>, key: &str) -> bool {
        rt.elements()
            .into_iter()
            .any(|e| !e.exiting && e.key.as_deref() == Some(key))
    }

    fn settle(rt: &mut Runtime<State>) {
        for _ in 0..40 {
            rt.frame(1.0 / 60.0);
        }
    }

    fn center(rt: &Runtime<State>, key: &str) -> (f32, f32) {
        let r = rt
            .elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("no {key}"))
            .rect;
        (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0)
    }

    fn click(rt: &mut Runtime<State>, key: &str) {
        let (x, y) = center(rt, key);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        settle(rt);
    }

    #[test]
    fn cmd_e_opens_the_dialog_with_the_vendor_check() {
        let ev = KeyEvent {
            key: Key::Command('e'),
            mods: Mods {
                cmd: true,
                ..Default::default()
            },
        };
        assert_eq!(crate::keys::action(&ev), Some(crate::keys::Action::Export));
        let mut s = state();
        s.select(Some(0));
        let mut rt = Runtime::new(s, crate::view::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.on_key = Some(crate::keys::on_key);
        settle(&mut rt);
        rt.key(ev);
        settle(&mut rt);
        assert!(rt.state.export.open, "⌘E opens Export");
        rt.state.export_plan_now();
        settle(&mut rt);
        for k in [
            "export-mode",
            "export-format",
            "export-dpi",
            "export-preview",
            "export-check",
            "export-go",
        ] {
            assert!(has(&rt, k), "{k}");
        }
        assert!(
            rt.state.export_warnings() >= 2,
            "{:?}",
            rt.state.export_checks()
        );
        assert!(has(&rt, "export-fix-0"), "Upscale… on the dpi line");
        // Gang sheet: its own settings; the selection doesn't matter.
        click(&mut rt, "export-mode-1");
        assert_eq!(rt.state.export_prefs().mode, Mode::Gang);
        assert!(has(&rt, "export-sheet") && has(&rt, "export-gap") && has(&rt, "export-bg"));
        click(&mut rt, "export-sheet-3");
        assert!(has(&rt, "export-custom"), "Custom shows its width field");
        click(&mut rt, "export-sheet-1");
        // Remembered for next time.
        assert_eq!(rt.state.prefs.prefs.export.mode, Mode::Gang);
        click(&mut rt, "export-cancel");
        assert!(!rt.state.export.open);
    }

    #[test]
    fn the_layers_context_menu_exports_that_design() {
        let mut rt = Runtime::new(
            state(),
            crate::view::view,
            (1440.0, 900.0),
            Env::new(true, 1.0),
        );
        settle(&mut rt);
        let (x, y) = center(&rt, "item-1");
        rt.pointer_move(x, y);
        rt.secondary_down(x, y);
        rt.secondary_up(x, y);
        settle(&mut rt);
        assert!(has(&rt, "item-menu-export"), "the context menu is up");
        click(&mut rt, "item-menu-export");
        assert!(rt.state.export.open);
        assert_eq!(rt.state.export_indices(), vec![1]);
        assert_eq!(rt.state.export_prefs().mode, Mode::Design);
    }
}
