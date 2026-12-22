//! Editing UI: the editing panel (the right side while an editing tool is
//! active: adjust, crop, remove background, magic wand, eyedropper, text,
//! halftone), the crop overlay, the left ruler, the media section, the menu
//! bar and the help sheets. Same look as `view.rs`
//! (design "B · Pro").

use rune::tok::type_;
use rune::{Color, Cursor, Cx, Drag, El, Phase, ScrollSpec, Tx, col, el, row, text};
use rune_kit::{
    Button, ButtonVariant, ControlSize, Dialog, IconButton, Keybind, Kit, NumberField, TextInput,
};

use crate::edit::{Adjust, BgMode};
use crate::icons;
use crate::keys::SHORTCUTS;
use crate::media::{self, MediaKind, ROLL_WIDTHS, SHEETS};
use crate::view::{RULER, c, label, muted, txt, value};
use crate::view_kit::{self, SliderRow};
use crate::{Gesture, Help, State, Tool, clamp_crop};

fn bar_fill() -> Color {
    c(0x17191e)
}
fn bar_line() -> Color {
    c(0x262a33)
}
pub(crate) fn hex(rgb: [u8; 3]) -> String {
    format!("#{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2])
}
pub(crate) fn rgb_color(rgb: [u8; 3]) -> Color {
    c(((rgb[0] as u32) << 16) | ((rgb[1] as u32) << 8) | rgb[2] as u32)
}
pub(crate) fn swatch(rgb: [u8; 3], size: f32) -> El {
    el().size(size, size)
        .radius(4.0)
        .fill(rgb_color(rgb))
        .border(1.0, c(0x4a505c))
}

// ── the editing panel (right side, while an editing tool is active) ───

type Get = fn(&Adjust) -> f32;
type Set = fn(&mut Adjust, f32);

/// An Adjust slider: name, range, step, unit, get, set.
type AdjustSlider = (&'static str, f32, f32, f32, &'static str, Get, Set);

/// Black and white points live in Levels now (the legacy fields map there).
const LIGHT: [AdjustSlider; 4] = [
    (
        "Exposure",
        -3.0,
        3.0,
        0.05,
        " EV",
        |a| a.exposure,
        |a, v| a.exposure = v,
    ),
    (
        "Brightness",
        -100.0,
        100.0,
        1.0,
        "",
        |a| a.brightness,
        |a, v| a.brightness = v,
    ),
    (
        "Contrast",
        -100.0,
        100.0,
        1.0,
        "",
        |a| a.contrast,
        |a, v| a.contrast = v,
    ),
    ("Gamma", 0.2, 3.0, 0.01, "", |a| a.gamma, |a, v| a.gamma = v),
];

const COLOR: [AdjustSlider; 5] = [
    (
        "Saturation",
        -100.0,
        100.0,
        1.0,
        "",
        |a| a.saturation,
        |a, v| a.saturation = v,
    ),
    (
        "Vibrance",
        -100.0,
        100.0,
        1.0,
        "",
        |a| a.vibrance,
        |a, v| a.vibrance = v,
    ),
    ("Hue", -180.0, 180.0, 1.0, "°", |a| a.hue, |a, v| a.hue = v),
    (
        "Temperature",
        -100.0,
        100.0,
        1.0,
        "",
        |a| a.temperature,
        |a, v| a.temperature = v,
    ),
    (
        "Tint",
        -100.0,
        100.0,
        1.0,
        "",
        |a| a.tint,
        |a, v| a.tint = v,
    ),
];

const DETAIL: [AdjustSlider; 2] = [
    (
        "Sharpen",
        0.0,
        300.0,
        5.0,
        " %",
        |a| a.sharpen,
        |a, v| a.sharpen = v,
    ),
    (
        "Radius",
        0.5,
        5.0,
        0.1,
        " px",
        |a| a.radius,
        |a, v| a.radius = v,
    ),
];

/// Sliders for a group of Adjust settings, and how many differ from default.
fn adjust_sliders(s: &State, k: &Kit, set: &[AdjustSlider]) -> (El, usize) {
    let a = s.item().map(|it| it.edits.adjust).unwrap_or_default();
    let d = Adjust::default();
    let mut body = view_kit::rows();
    let mut changed = 0;
    for &(name, lo, hi, step, unit, get, put) in set {
        let v = get(&a);
        if v != get(&d) && name != "Radius" {
            changed += 1;
        }
        let mut row = SliderRow::new(
            format!("adj-{name}"),
            name,
            v,
            lo..=hi,
            move |s: &mut State, v, done| s.edit_live(done, |e| put(&mut e.adjust, v)),
        )
        .step(step)
        .unit(unit.trim())
        .default(get(&d));
        if lo < 0.0 {
            row = row.bipolar();
        }
        body = body.child(row.build(s, k));
    }
    (body, changed)
}

/// A collapsible group in the editing panel; `note` sits at the right of
/// the header (e.g. "2 changed").
pub(crate) fn group(s: &State, name: &'static str, note: Option<String>, body: El) -> El {
    let open = !s.folded.contains(&name);
    view_kit::section(
        view_kit::header(
            format!("grp-{name}"),
            name,
            open,
            note,
            move |s: &mut State| s.toggle_group(name),
        ),
        open,
        body,
    )
}

pub(crate) fn changed_note(n: usize) -> Option<String> {
    (n > 0).then(|| format!("{n} changed"))
}

/// Two equal columns.
pub(crate) fn pair(a: El, b: El) -> El {
    row().w_full().gap(8.0).child(half(a)).child(half(b))
}

pub(crate) fn wide_button(e: El) -> El {
    col().grow(1.0).shrink().min_w(0.0).child(e.w_full())
}

fn adjust_panel(s: &State, k: &Kit, layer: &mut Vec<El>) -> Vec<El> {
    let (light, nl) = adjust_sliders(s, k, &LIGHT);
    let (color, nc) = adjust_sliders(s, k, &COLOR);
    let (detail, nd) = adjust_sliders(s, k, &DETAIL);
    let (noise, nn) = crate::view_tools::denoise_body(s, k);
    let detail = detail.child(view_kit::divider()).child(noise);
    let nd = nd + nn;
    let e = s.item().map(|it| it.edits).unwrap_or_default();
    let has = s.item().is_some();
    let b = |ic: &'static rune::Icon, help: &str, on: bool, f: fn(&mut State)| {
        IconButton::new(ic)
            .variant(rune_kit::IconButtonVariant::Ghost)
            .pressed(on)
            .disabled(!has)
            .help(help.to_string())
            .size_px(30.0, 28.0)
            .on_press(move |s: &mut State| f(s))
            .build(k)
    };
    let turns = e.quarter_turns % 4;
    let transform = row()
        .w_full()
        .gap(4.0)
        .center_y()
        .child(b(
            &icons::ROTATE_CW,
            "Rotate 90° clockwise (the size follows)",
            false,
            |s| s.rotate_selected(),
        ))
        .child(b(
            &icons::FLIP_H,
            "Flip horizontal (mirror left–right)",
            e.flip_h,
            |s| s.edit(|e| e.flip_horizontal()),
        ))
        .child(b(
            &icons::FLIP_V,
            "Flip vertical (mirror top–bottom)",
            e.flip_v,
            |s| s.edit(|e| e.flip_vertical()),
        ))
        .child(b(
            &icons::INVERT,
            "Invert (negative colors)",
            e.invert,
            |s| s.edit(|e| e.invert = !e.invert),
        ))
        .child(el().grow(1.0))
        .child(label(if turns == 0 {
            String::new()
        } else {
            format!("Rotated {}°", turns as u32 * 90)
        }));
    let nt = (turns != 0) as usize + e.flip_h as usize + e.flip_v as usize + e.invert as usize;
    vec![
        group(s, "Light", changed_note(nl), light),
        crate::view_tools::levels_group(s, k),
        crate::view_tools::curves_group(s, k),
        group(s, "Color", changed_note(nc), color),
        crate::view_tools::replace_group(s, k, layer),
        group(s, "Detail", changed_note(nd), detail),
        crate::view_tools::upscale_group(s, k),
        group(s, "Transform", changed_note(nt), transform),
    ]
}

fn bg_panel(s: &State, k: &Kit, wand: bool) -> Vec<El> {
    let bg = s.bg;
    let it = s.item();
    let (choke, feather, solid) = it
        .map(|it| (it.edits.choke_px, it.edits.feather_px, it.edits.solid_edges))
        .unwrap_or((0, 0.0, None));
    let on = it.and_then(|it| it.edits.remove_bg);
    let mut pick = view_kit::rows()
        .child(
            row()
                .w_full()
                .gap(10.0)
                .center_y()
                .child(swatch(bg.color, 24.0))
                .child(
                    col()
                        .grow(1.0)
                        .shrink()
                        .gap(1.0)
                        .child(view_kit::value(hex(bg.color)))
                        .child(view_kit::label(match on {
                            Some(r) if r.mode == BgMode::Global => "Clearing everywhere",
                            Some(_) => "Clearing the connected area",
                            None if wand => "Click the artwork to clear an area",
                            None => "Click the artwork to pick a color",
                        })),
                )
                .help(if wand {
                    "Click the artwork: the connected area of that color is cleared (no ink, no white)."
                } else {
                    "Click the artwork to pick the color to clear. Cleared pixels get no ink and no white."
                }.to_string()),
        );
    if !wand {
        pick = pick.child(view_kit::segmented_row(
            "Area",
            view_kit::Segmented::new(
                "bg-mode",
                &["Connected", "Global"],
                Some((bg.mode == BgMode::Global) as usize),
                |s: &mut State, i| {
                    s.bg.mode = if i == 1 {
                        BgMode::Global
                    } else {
                        BgMode::Flood
                    };
                    s.bg_changed(true);
                },
            )
            .help(0, "Flood: only the area connected to the click")
            .help(1, "Every pixel of that color"),
        ));
    }
    pick = pick.child(
        SliderRow::new(
            "bg-tolerance",
            "Tolerance",
            bg.tolerance,
            0.0..=100.0,
            |s: &mut State, v, done| {
                s.bg.tolerance = v;
                s.bg_changed(done);
            },
        )
        .step(1.0)
        .build(s, k),
    );
    if !wand {
        let quick = |t: &str, rgb: [u8; 3]| {
            Button::new(t.to_string())
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Small)
                .disabled(it.is_none())
                .on_press(move |s: &mut State| s.remove_color(rgb))
                .build(k)
        };
        pick = pick.child(pair(
            quick("Remove white", [255, 255, 255]),
            quick("Remove black", [0, 0, 0]),
        ));
    }
    let edges = view_kit::rows()
        .child(
            SliderRow::new(
                "bg-choke",
                "Choke",
                choke as f32,
                0.0..=10.0,
                |s: &mut State, v, done| s.edit_live(done, |e| e.choke_px = v.round() as u32),
            )
            .step(1.0)
            .unit("px")
            .default(0.0)
            .help("Shrinks the opaque area")
            .build(s, k),
        )
        .child(
            SliderRow::new(
                "bg-feather",
                "Feather",
                feather,
                0.0..=10.0,
                |s: &mut State, v, done| s.edit_live(done, |e| e.feather_px = v),
            )
            .step(0.5)
            .unit("px")
            .default(0.0)
            .help("Softens the opaque area's edge inward")
            .build(s, k),
        )
        .child(view_kit::switch_row(
            k,
            "bg-solid",
            "Remove ghost pixels",
            Some(
                "Every pixel fully opaque or fully clear: no speckled white halo around soft edges",
            ),
            solid.is_some(),
            |s: &mut State| {
                s.edit(|e| {
                    e.solid_edges = match e.solid_edges {
                        Some(_) => None,
                        None => Some(opendtf_rip::edit::SOLID_EDGE_CUTOFF),
                    }
                })
            },
        ));
    let edges = match solid {
        Some(t) => edges.child(
            SliderRow::new(
                "bg-solid-cutoff",
                "Cutoff",
                t as f32 / 255.0 * 100.0,
                1.0..=100.0,
                |s: &mut State, v, done| {
                    s.edit_live(done, |e| {
                        e.solid_edges = Some((v / 100.0 * 255.0).round().clamp(1.0, 255.0) as u8)
                    })
                },
            )
            .step(1.0)
            .unit("%")
            .default(opendtf_rip::edit::SOLID_EDGE_CUTOFF as f32 / 255.0 * 100.0)
            .build(s, k),
        ),
        None => edges,
    };
    let n_edges = (choke > 0) as usize + (feather > 0.0) as usize + solid.is_some() as usize;
    vec![
        group(
            s,
            "Color to clear",
            on.is_some().then(|| "on".to_string()),
            pick,
        ),
        group(s, "Edges", changed_note(n_edges), edges),
    ]
}

/// Crop aspect presets: name, width / height (0 = free).
pub const CROP_ASPECTS: [(&str, f32); 5] = [
    ("Free", 0.0),
    ("1:1", 1.0),
    ("4:3", 4.0 / 3.0),
    ("3:2", 1.5),
    ("16:9", 16.0 / 9.0),
];

/// A ratio preset's width : height ("4:3" → [4, 3]); None for "Free".
pub fn preset_ratio(name: &str) -> Option<[f32; 2]> {
    let (w, h) = name.split_once(':')?;
    let (w, h) = (w.trim().parse::<f32>().ok()?, h.trim().parse::<f32>().ok()?);
    (w > 0.0 && h > 0.0).then_some([w, h])
}

/// Width and height swapped (the options bar's ⇄).
pub fn swap_ratio(r: [f32; 2]) -> [f32; 2] {
    [r[1], r[0]]
}

fn crop_field(i: usize, name: &'static str, s: &State, k: &Kit) -> El {
    NumberField::new(&s.crop_fields[i])
        .label(name)
        .prefix(name)
        .suffix(s.unit())
        .range(0.0..=5000.0)
        .step(if s.inch { 0.01 } else { 1.0 })
        .decimals(if s.inch { 2 } else { 0 })
        .text_style(view_kit::BODY)
        .height(view_kit::CONTROL_H)
        .on_edit(move |s: &mut State| &mut s.crop_fields[i])
        .on_commit(move |s: &mut State, v| s.commit_crop_field(i, v))
        .build(k)
        .w_full()
}

fn crop_panel(s: &State, k: &Kit) -> Vec<El> {
    // The ratio, Clear and Apply are in the options bar; the panel keeps the
    // crop box's exact position and size.
    let bx = view_kit::rows()
        .child(pair(crop_field(0, "X", s, k), crop_field(1, "Y", s, k)))
        .child(pair(crop_field(2, "W", s, k), crop_field(3, "H", s, k)));
    vec![group(s, "Box", None, bx)]
}

fn eyedropper_panel(s: &State, k: &Kit) -> Vec<El> {
    let bg = s.bg;
    let body = view_kit::rows()
        .child(
            row()
                .w_full()
                .gap(10.0)
                .center_y()
                .child(swatch(bg.color, 28.0))
                .child(view_kit::value(hex(bg.color)))
                .help("Click the artwork to pick a color for Remove background".to_string()),
        )
        .child(
            Button::new("Remove this color")
                .variant(ButtonVariant::Contrast)
                .control_size(ControlSize::Small)
                .disabled(s.item().is_none())
                .on_press(|s: &mut State| {
                    let c = s.bg.color;
                    s.remove_color(c);
                    s.set_tool(Tool::RemoveBg);
                })
                .build(k)
                .w_full(),
        );
    vec![group(s, "Picked color", None, body)]
}

/// The font field and its list, for `place` ("font": the Text panel,
/// "font-bar": the options bar), `width` points wide when open.
pub(crate) fn font_popover(
    s: &State,
    k: &Kit,
    layer: &mut Vec<El>,
    place: &'static str,
    width: f32,
) -> El {
    use crate::fontpick;
    use rune::Key;
    let all = crate::textart::system_fonts();
    let open = s.open == Some(place);
    let search_key = format!("{place}-search");
    let focus_key = search_key.clone();
    let trigger = view_kit::select_button(format!("{place}-trigger"), &s.text.font_name(), open)
        .help(format!(
            "{} installed fonts · ↑ ↓ to try the next one",
            all.len()
        ))
        .on_press(move |s: &mut State, tx: &mut Tx| {
            if s.open == Some(place) {
                s.close_font_picker(true);
            } else {
                s.close_font_picker(true);
                s.open_font_picker_at(place);
                tx.focus(&focus_key, false);
            }
        })
        .on_key_preview(|s: &mut State, ev: &rune::KeyEvent, _: &mut Tx| {
            if s.font_picker_open() {
                return false;
            }
            match ev.key {
                Key::Up => s.font_step_closed(-1),
                Key::Down => s.font_step_closed(1),
                _ => return false,
            }
            true
        });
    let search = TextInput::new(&s.font_query)
        .placeholder("Search fonts")
        .label("Search fonts")
        .on_edit(|s: &mut State| &mut s.font_query)
        .on_change(|s: &mut State, _: &mut Tx| s.font_query_changed())
        .on_key(|s: &mut State, ev: &rune::KeyEvent, _: &mut Tx| {
            match ev.key {
                Key::Up => s.font_step(-1),
                Key::Down => s.font_step(1),
                Key::Enter => s.close_font_picker(true),
                Key::Escape => s.close_font_picker(false),
                _ => return false,
            }
            true
        })
        .width(None)
        .build(k)
        .w_full()
        .key(search_key);
    let ink = crate::theme::map(0xe6e8ec);
    let ink = [(ink >> 16) as u8, (ink >> 8) as u8, ink as u8];
    let rows = if open { s.font_rows() } else { Vec::new() };
    let mut list = col().w_full().gap(1.0);
    let mut section: Option<bool> = None;
    for (n, r) in rows.iter().enumerate() {
        if section != Some(r.recent) {
            section = Some(r.recent);
            let title = if r.recent { "RECENT" } else { "ALL FONTS" };
            list = list.child(
                text(title)
                    .font(view_kit::TINY)
                    .color(muted())
                    .px(8.0)
                    .pt(if n == 0 { 2.0 } else { 8.0 })
                    .pb(2.0),
            );
        }
        let e = &all[r.font];
        let hi = s.font_hi == Some(n);
        let current = s.text.font_file.as_ref() == Some(&e.path) && s.text.face == e.face;
        let name: El = match crate::textart::font_preview(e, ink) {
            Some(px) => {
                let (w, h) = (px.size().0 as f32 / 2.0, px.size().1 as f32 / 2.0);
                el().w(w.min(width - 30.0))
                    .h(h)
                    .pixels_fit(&px, rune::SurfaceFit::Fit)
            }
            None => text(e.name.clone())
                .font(view_kit::BODY)
                .color(txt())
                .max_lines(1),
        };
        let (path, face) = (e.path.clone(), e.face);
        let mut line = row()
            .key(format!("{place}-row-{n}"))
            .role("option")
            .label(e.name.clone())
            .w_full()
            .min_h(26.0)
            .px(8.0)
            .gap(6.0)
            .radius(4.0)
            .center_y();
        if hi {
            line = line.fill(view_kit::hover());
        }
        list = list.child(
            line.hover(view_kit::hover())
                .cursor(Cursor::Pointer)
                .help(e.name.clone())
                .child(col().grow(1.0).shrink().min_w(0.0).child(name))
                .child(
                    text(if current { "✓" } else { "" })
                        .font(view_kit::BODY)
                        .color(muted()),
                )
                .on_press(move |s: &mut State| s.pick_font(path.clone(), face)),
        );
    }
    if open && rows.is_empty() {
        list = list.child(view_kit::label("No font matches").px(8.0).py(6.0));
    }
    let menu = col().w_full().gap(4.0).padding(4.0).child(search).child(
        col()
            .w_full()
            .max_h(300.0)
            .min_h(0.0)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .child(list),
    );
    let _ = fontpick::MAX_ROWS;
    rune_kit::Popover::new(place)
        .trigger(trigger)
        .placement(if place == "font" {
            rune_kit::Placement::BottomEnd
        } else {
            rune_kit::Placement::BottomStart
        })
        .width(width)
        .child(menu)
        .open(open)
        .on_close(|s: &mut State| s.close_font_picker(true))
        .build(k, layer)
}

fn text_panel(s: &State, k: &Kit, layer: &mut Vec<El>) -> Vec<El> {
    // New text is made on the canvas (click, or drag a box); this field
    // edits the text being edited or selected too.
    let input = TextInput::new(&s.text_edit)
        .placeholder("Type on the canvas or here")
        .label("Text")
        .on_edit(|s: &mut State| &mut s.text_edit)
        .on_change(|s: &mut State, _: &mut Tx| s.text_live("typing", false))
        .on_blur(|s: &mut State, _: &mut Tx| s.end_text_gesture())
        .width(None)
        .build(k)
        .w_full()
        .help("Click the sheet to type new text, or drag out a box for text that wraps; click text to edit it")
        .help_delay(crate::view::QUICK_TIP);
    // The text box's exact size (the same W × H as Arrange: unlock the link
    // for independent width and height), then the type size.
    // Font, type size and fill are in the options bar; the panel keeps the
    // box's exact size and the detail settings.
    let size = s
        .item()
        .filter(|it| it.text.is_some())
        .map(|it| view_kit::rows().child(crate::view::size_fields(s, k, it)));
    let spacing = view_kit::rows()
        .child(
            SliderRow::new(
                "text-tracking",
                "Letters",
                s.text.tracking,
                -200.0..=1000.0,
                |s: &mut State, v, done| {
                    s.text.tracking = v;
                    s.text_live("tracking", done)
                },
            )
            .step(10.0)
            .default(0.0)
            .help("Letter spacing, in thousandths of an em")
            .build(s, k),
        )
        .child(
            SliderRow::new(
                "text-leading",
                "Lines",
                s.text.line_height,
                0.5..=3.0,
                |s: &mut State, v, done| {
                    s.text.line_height = v;
                    s.text_live("leading", done)
                },
            )
            .step(0.05)
            .unit("×")
            .default(1.0)
            .help("Line spacing, a multiple of the font's own")
            .build(s, k),
        );
    let outline_on = s.text.stroke_pt > 0.0;
    let mut outline = view_kit::rows().child(view_kit::switch_row(
        k,
        "text-outline",
        "Outline",
        Some("A border around the letters, drawn sharp at print size"),
        outline_on,
        |s: &mut State| {
            s.text.stroke_pt = if s.text.stroke_pt > 0.0 { 0.0 } else { 2.0 };
            s.text_live("outline", true);
        },
    ));
    if outline_on {
        outline = outline
            .child(
                SliderRow::new(
                    "text-stroke",
                    "Width",
                    s.text.stroke_pt,
                    0.5..=12.0,
                    |s: &mut State, v, done| {
                        s.text.stroke_pt = v;
                        s.text_live("stroke", done)
                    },
                )
                .step(0.5)
                .unit("pt")
                .default(2.0)
                .build(s, k),
            )
            .child(view_kit::control_row(
                "Color",
                crate::colorpick::color_well(
                    s,
                    k,
                    layer,
                    crate::colorpick::ColorTarget::TextStroke,
                    20.0,
                ),
            ));
    }
    let mut out = vec![group(s, "Text", None, view_kit::rows().child(input))];
    if let Some(size) = size {
        out.push(group(s, "Size", None, size));
    }
    out.push(group(s, "Spacing", None, spacing));
    out.push(group(
        s,
        "Outline",
        outline_on.then(|| "on".to_string()),
        outline,
    ));
    out
}

fn halftone_panel(s: &State, k: &Kit, layer: &mut Vec<El>) -> Vec<El> {
    let h = s.halftone_shown();
    // Dots from follows the shirt until it's picked by hand.
    let auto = if s.dots_auto() {
        " · auto: follows the shirt until you pick one"
    } else {
        ""
    };
    let on = s.item().is_some_and(|it| it.halftone.is_some());
    let mut body = view_kit::rows().child(view_kit::switch_row(
        k,
        "ht-on",
        "Halftone",
        Some(if s.item().is_none() {
            "Select an artwork first"
        } else {
            "Turn the artwork into a dot screen; every change shows live"
        }),
        on,
        |s: &mut State| {
            let on = s.item().is_some_and(|it| it.halftone.is_some());
            s.set_halftone(!on)
        },
    ));
    body = body
        .child(view_kit::segmented_row(
            "Pattern",
            view_kit::Segmented::new(
                "ht-pattern",
                &["Dots", "Lines", "Cross", "Grid"],
                Some(h.pattern),
                |s: &mut State, i| s.halftone_live(true, |h| h.pattern = i),
            ),
        ))
        .child(
            SliderRow::new(
                "lpi",
                "Frequency",
                h.lpi,
                10.0..=65.0,
                |s: &mut State, v, done| s.halftone_live(done, |h| h.lpi = v),
            )
            .step(1.0)
            .unit("lpi")
            .default(crate::Halftone::default().lpi)
            .help("Lines per inch")
            .build(s, k),
        )
        .child(
            SliderRow::new(
                "angle",
                "Angle",
                h.angle,
                0.0..=90.0,
                |s: &mut State, v, done| s.halftone_live(done, |h| h.angle = v),
            )
            .step(1.0)
            .unit("°")
            .default(crate::Halftone::default().angle)
            .build(s, k),
        )
        .child(view_kit::segmented_row(
            "Dots from",
            view_kit::Segmented::new(
                "ht-from",
                &["Dark areas", "Light areas"],
                Some(h.from_light as usize),
                |s: &mut State, i| s.set_dots_from(i == 1),
            )
            .help(0, format!("Big dots where the art is dark: for white and light shirts{auto}"))
            .help(
                1,
                format!("Big dots where the art is light: for dark shirts with Knock out, so the shirt fills the shadows{auto}"),
            ),
        ))
        .child(view_kit::switch_row(
            k,
            "ht-knockout",
            "Knock out",
            Some("The shirt shows between the dots"),
            h.knockout,
            |s: &mut State| s.halftone_live(true, |h| h.knockout = !h.knockout),
        ));
    vec![
        crate::view_knockout::knockout_group(s, k, layer),
        group(s, "Halftone", on.then(|| "on".to_string()), body),
    ]
}

/// The right panel while an editing tool is active: the tool's controls in
/// collapsible groups (the tool, Reset and Done are in the tool bar).
pub fn edit_panel(s: &State, k: &Kit, layer: &mut Vec<El>) -> El {
    let groups = match s.tool {
        Tool::Adjust => adjust_panel(s, k, layer),
        Tool::Crop => crop_panel(s, k),
        Tool::RemoveBg => bg_panel(s, k, false),
        Tool::Wand => bg_panel(s, k, true),
        Tool::Eyedropper => eyedropper_panel(s, k),
        Tool::Text => text_panel(s, k, layer),
        Tool::Halftone => halftone_panel(s, k, layer),
        Tool::Select | Tool::Pan => Vec::new(),
    };
    // Text and halftone don't need a selection to show their controls.
    let needs_item = !matches!(s.tool, Tool::Text | Tool::Halftone | Tool::Eyedropper);
    // The image preview, Before / After and histogram are for image edits;
    // the Text tool shows only its own groups.
    let mut body = col().w_full();
    if s.tool != Tool::Text {
        body = body.child(crate::view_preview::preview_panel(s, k, layer));
    }
    if needs_item && s.item().is_none() {
        body = body.child(
            view_kit::empty("Click an artwork on the sheet (or in the list) to edit it.")
                .px(view_kit::PAD)
                .py(12.0),
        );
    } else {
        body = body.children(groups);
    }
    col()
        .key("inspector")
        .w(320.0)
        .h_full()
        .fill(bar_fill())
        .border_sides([0.0, 0.0, 0.0, 1.0], bar_line())
        .child(
            col()
                .w_full()
                .grow(1.0)
                .shrink()
                .min_h(0.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(body),
        )
}

// ── compare overlay ───────────────────────────────────────────────────

/// A label on the design while comparing ("Before", "After").
fn compare_badge(t: &str, fill: Color, ink: Color) -> El {
    row()
        .px(9.0)
        .h(22.0)
        .radius(6.0)
        .center()
        .fill(fill)
        .child(
            text(t.to_string())
                .font(rune::TextStyle::new(12.0, 700.0))
                .color(ink)
                .max_lines(1),
        )
        .inert()
}

fn before_badge() -> El {
    compare_badge("Before", c(0xe5b94e), c(0x1a1406))
}

/// The canvas while the tool bar compares: Before outlined in amber, or
/// Split's Before half, divider and handle. View only: the design and its
/// edits are untouched.
pub fn compare_overlay(s: &State) -> Vec<El> {
    use crate::compare::Compare;
    let Some(i) = s.primary().filter(|_| s.can_compare()) else {
        return Vec::new();
    };
    let it = &s.items[i];
    let z = s.zoom;
    let (x, y, w, h) = (it.x_mm * z, it.y_mm * z, it.w_mm * z, it.h_mm() * z);
    let badges = |left: El, right: Option<El>| {
        row()
            .absolute(x + 10.0, y + 10.0)
            .w((w - 20.0).max(0.0))
            .child(left)
            .child(el().grow(1.0))
            .children(right)
            .inert()
    };
    match s.compare.mode {
        Compare::After => Vec::new(),
        Compare::Before => vec![
            el().key("compare-outline")
                .absolute(x, y)
                .size(w, h)
                .border(2.0, c(0xe5b94e))
                .inert(),
            badges(before_badge(), None).key("compare-badges"),
        ],
        Compare::Split => {
            let at = (s.compare.split.clamp(0.0, 1.0) * w).round();
            let mut out = Vec::new();
            // Before, clipped to the left of the divider (After is the
            // design itself, underneath).
            if let Some(px) = s.before_pixels(i) {
                out.push(
                    el().key("compare-before")
                        .absolute(x, y)
                        .size(at, h)
                        .clip_rounded(0.0)
                        .inert()
                        .child(
                            el().absolute(0.0, 0.0)
                                .size(w, h)
                                .pixels_fit(px, rune::SurfaceFit::Fill),
                        ),
                );
            }
            out.push(
                badges(
                    before_badge(),
                    Some(compare_badge("After", c(0xf2f3f5), c(0x111317))),
                )
                .key("compare-badges"),
            );
            let drag = move |s: &mut State, d: &mut Drag, _: &mut Tx| {
                let Some(w) = s.items.get(i).map(|it| it.w_mm * s.zoom) else {
                    return;
                };
                match d.phase {
                    Phase::Down => {
                        s.gesture = Some(Gesture::Split {
                            start: s.compare.split,
                        })
                    }
                    Phase::Move => {
                        if let Some(Gesture::Split { start }) = s.gesture {
                            s.compare.split = (start + d.dx / w.max(1.0)).clamp(0.0, 1.0);
                        }
                    }
                    Phase::Up => s.gesture = None,
                }
            };
            // The divider: a white line in a wider grab strip, and its handle.
            out.push(
                el().key("compare-divider")
                    .role("slider")
                    .label("Compare divider")
                    .absolute(x + at - 8.0, y)
                    .size(16.0, h)
                    .cursor(Cursor::ResizeColumn)
                    .on_drag(drag)
                    .child(
                        el().absolute(6.0, 0.0)
                            .size(4.0, h)
                            .fill(c(0x000000).alpha(0.35))
                            .inert(),
                    )
                    .child(
                        el().absolute(7.0, 0.0)
                            .size(2.0, h)
                            .fill(c(0xffffff))
                            .inert(),
                    ),
            );
            out.push(
                el().key("compare-handle")
                    .role("slider")
                    .label("Compare divider")
                    .absolute(x + at - 14.0, y + h / 2.0 - 14.0)
                    .size(28.0, 28.0)
                    .radius(14.0)
                    .fill(c(0xffffff))
                    .border(1.0, c(0x000000).alpha(0.35))
                    .center()
                    .cursor(Cursor::ResizeColumn)
                    .on_drag(drag)
                    .child(rune::icon(&icons::SPLIT_HANDLE, 14.0).color(c(0x1a1a1e))),
            );
            out
        }
    }
}

// ── crop overlay ──────────────────────────────────────────────────────

/// Handle `h` (0..8 clockwise from top-left; 8 = the whole box) dragged by
/// (du, dv) of the image size.
fn drag_crop(start: [f32; 4], h: u8, du: f32, dv: f32) -> [f32; 4] {
    let [x, y, w, hh] = start;
    let (mut l, mut t, mut r, mut b) = (x, y, x + w, y + hh);
    match h {
        8 => {
            return clamp_crop([x + du, y + dv, w, hh]);
        }
        _ => {
            if matches!(h, 0 | 6 | 7) {
                l = (l + du).clamp(0.0, r - 0.02);
            }
            if matches!(h, 2..=4) {
                r = (r + du).clamp(l + 0.02, 1.0);
            }
            if matches!(h, 0..=2) {
                t = (t + dv).clamp(0.0, b - 0.02);
            }
            if matches!(h, 4..=6) {
                b = (b + dv).clamp(t + 0.02, 1.0);
            }
        }
    }
    clamp_crop([l, t, r - l, b - t])
}

/// The crop box over the selected item: dimmed outside, eight handles.
pub fn crop_overlay(s: &State, i: usize) -> Vec<El> {
    let Some(it) = s.items.get(i) else {
        return Vec::new();
    };
    let z = s.zoom;
    let (x, y, w, h) = (it.x_mm * z, it.y_mm * z, it.w_mm * z, it.h_mm() * z);
    let [cx, cy, cw, ch] = s.crop;
    let (bx, by, bw, bh) = (x + cx * w, y + cy * h, cw * w, ch * h);
    let dim = || c(0x000000).alpha(0.55);
    let mut out = vec![
        el().absolute(x, y).size(w, by - y).fill(dim()),
        el().absolute(x, by + bh)
            .size(w, y + h - by - bh)
            .fill(dim()),
        el().absolute(x, by).size(bx - x, bh).fill(dim()),
        el().absolute(bx + bw, by)
            .size(x + w - bx - bw, bh)
            .fill(dim()),
    ];
    let drag = move |hdl: u8| {
        move |s: &mut State, d: &mut Drag, _: &mut Tx| {
            let Some(it) = s.items.get(i) else { return };
            let (w, h) = (it.w_mm * s.zoom, it.h_mm() * s.zoom);
            match d.phase {
                Phase::Down => {
                    s.gesture = Some(Gesture::Crop {
                        start: s.crop,
                        handle: hdl,
                    })
                }
                Phase::Move => {
                    if let Some(Gesture::Crop { start, handle }) = s.gesture {
                        s.crop = drag_crop(start, handle, d.dx / w, d.dy / h);
                        if let Some(r) = s.crop_ratio() {
                            s.crop = crate::fit_aspect(s.crop, handle, r);
                        }
                        s.sync_crop_fields();
                    }
                }
                Phase::Up => s.gesture = None,
            }
        }
    };
    // Thirds guides and the box (drag inside to move it).
    let mut boxed = el()
        .key("crop-box")
        .absolute(bx, by)
        .size(bw, bh)
        .border(1.5, c(0xffffff))
        .cursor(Cursor::Pointer)
        .on_drag(drag(8));
    for k in 1..3 {
        let f = k as f32 / 3.0;
        boxed = boxed
            .child(
                el().absolute(bw * f, 0.0)
                    .size(1.0, bh)
                    .fill(c(0xffffff).alpha(0.35)),
            )
            .child(
                el().absolute(0.0, bh * f)
                    .size(bw, 1.0)
                    .fill(c(0xffffff).alpha(0.35)),
            );
    }
    out.push(boxed);
    let pts = [
        (bx, by),
        (bx + bw / 2.0, by),
        (bx + bw, by),
        (bx + bw, by + bh / 2.0),
        (bx + bw, by + bh),
        (bx + bw / 2.0, by + bh),
        (bx, by + bh),
        (bx, by + bh / 2.0),
    ];
    for (n, (px, py)) in pts.into_iter().enumerate() {
        out.push(
            el().key(format!("crop-handle-{n}"))
                .role("button")
                .label("Crop handle")
                .absolute(px - 5.0, py - 5.0)
                .size(10.0, 10.0)
                .radius(2.0)
                .fill(c(0xffffff))
                .border(1.5, c(0x4c8dff))
                .cursor(Cursor::Pointer)
                .on_drag(drag(n as u8)),
        );
    }
    out
}

// ── rulers ────────────────────────────────────────────────────────────

/// The rulers, pinned to the canvas's top and left edges over the sheet.
/// Their ticks start at the sheet's origin (`o`, canvas points), so the
/// numbers move with the sheet as it pans and zooms.
pub fn rulers(s: &State, o: [f32; 2]) -> [El; 3] {
    let z = s.zoom;
    // Before the first layout the canvas size is unknown: draw generously.
    let view = |v: f32| if v > 0.0 { v } else { 4000.0 };
    let tick = || c(0x3a3f4a);
    let num = |l: String| text(l).font(type_::LABEL).color(c(0x8a92a0));
    let mut top = el()
        .key("ruler-top")
        .absolute(0.0, 0.0)
        .w_full()
        .h(RULER)
        .fill(bar_fill())
        .border_sides([0.0, 0.0, 1.0, 0.0], bar_line());
    for t in crate::pan::ticks(o[0], z, s.roll_mm, view(s.view_size[0]), s.inch, 40.0) {
        let (y, len) = if t.big { (8.0, 14.0) } else { (15.0, 7.0) };
        top = top.child(el().absolute(t.at, y).size(1.0, len).fill(tick()));
        if let Some(l) = t.label {
            top = top.child(num(l).absolute(t.at + 3.0, 1.0));
        }
    }
    let mut left = el()
        .key("ruler-left")
        .absolute(0.0, 0.0)
        .w(RULER)
        .h_full()
        .fill(bar_fill())
        .border_sides([0.0, 1.0, 0.0, 0.0], bar_line());
    for t in crate::pan::ticks(o[1], z, s.length_mm(), view(s.view_size[1]), s.inch, 30.0) {
        let (x, len) = if t.big { (8.0, 14.0) } else { (15.0, 7.0) };
        left = left.child(el().absolute(x, t.at).size(len, 1.0).fill(tick()));
        if let Some(l) = t.label {
            left = left.child(num(l).absolute(2.0, t.at + 2.0));
        }
    }
    let corner = el()
        .key("ruler-corner")
        .absolute(0.0, 0.0)
        .size(RULER, RULER)
        .fill(bar_fill())
        .border_sides([0.0, 1.0, 1.0, 0.0], bar_line());
    [top, left, corner]
}

// ── media section ─────────────────────────────────────────────────────

fn media_field(i: usize, name: &'static str, s: &State, k: &Kit) -> El {
    NumberField::new(&s.media_fields[i])
        .label(name)
        .prefix(name)
        .suffix(s.unit())
        .range(0.0..=100_000.0)
        .step(if s.inch { 0.1 } else { 1.0 })
        .decimals(if s.inch { 2 } else { 0 })
        .text_style(view_kit::BODY)
        .height(view_kit::CONTROL_H)
        .on_edit(move |s: &mut State| &mut s.media_fields[i])
        .on_commit(move |s: &mut State, v| s.commit_media_field(i, v))
        .build(k)
        .w_full()
}

fn half(e: El) -> El {
    col().grow(1.0).shrink().min_w(0.0).child(e)
}

pub fn media_section(s: &State, k: &Kit, layer: &mut Vec<El>) -> El {
    let m = s.media;
    let mut body = view_kit::rows().child(view_kit::segmented_row(
        "Media",
        view_kit::Segmented::new(
            "media-kind",
            &["Roll", "Sheet"],
            Some((m.kind == MediaKind::Sheet) as usize),
            |s: &mut State, i| {
                s.set_media(|m| {
                    m.kind = if i == 1 {
                        MediaKind::Sheet
                    } else {
                        MediaKind::Roll
                    }
                })
            },
        ),
    ));
    match m.kind {
        MediaKind::Roll => {
            let opts: Vec<view_kit::Opt> = ROLL_WIDTHS
                .iter()
                .map(|r| view_kit::Opt::new(r.0, None))
                .collect();
            body = body.child(view_kit::select_row(
                s,
                k,
                layer,
                "roll",
                "Roll width",
                &opts,
                m.roll_preset,
                |s: &mut State, i, _: &mut Tx| s.set_media(|m| m.roll_preset = i),
            ));
            if m.roll_preset == media::CUSTOM_ROLL {
                body = body.child(view_kit::control_row("Width", media_field(0, "W", s, k)));
            }
            let fixed = m.roll_length_mm.is_some();
            body = body
                .child(view_kit::segmented_row(
                    "Length",
                    view_kit::Segmented::new(
                        "roll-length",
                        &["Auto", "Fixed"],
                        Some(fixed as usize),
                        |s: &mut State, i| {
                            s.set_media(|m| {
                                m.roll_length_mm =
                                    (i == 1).then_some(m.roll_length_mm.unwrap_or(1000.0))
                            })
                        },
                    )
                    .help(0, "Auto length: fits the content, no limit")
                    .help(1, "A fixed roll length"),
                ))
                .children(fixed.then(|| view_kit::control_row("", media_field(1, "L", s, k))))
                .child(view_kit::info_row(
                    if fixed {
                        "Length (fixed)"
                    } else {
                        "Length (auto, no limit)"
                    },
                    s.fmt_len(s.length_mm()),
                ));
        }
        MediaKind::Sheet => {
            let opts: Vec<view_kit::Opt> = SHEETS
                .iter()
                .map(|r| view_kit::Opt::new(r.0, None))
                .collect();
            body = body.child(view_kit::select_row(
                s,
                k,
                layer,
                "sheet",
                "Sheet size",
                &opts,
                m.sheet_preset,
                |s: &mut State, i, _: &mut Tx| s.set_media(|m| m.sheet_preset = i),
            ));
            if m.sheet_preset == media::CUSTOM_SHEET {
                body = body.child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .child(half(media_field(2, "W", s, k)))
                        .child(half(media_field(3, "H", s, k))),
                );
            }
            let [w, h] = m.sheet_size();
            body = body
                .child(view_kit::segmented_row(
                    "Orientation",
                    view_kit::Segmented::new(
                        "orientation",
                        &["Portrait", "Landscape"],
                        Some(m.landscape as usize),
                        |s: &mut State, i| s.set_media(|m| m.landscape = i == 1),
                    ),
                ))
                .child(view_kit::info_row(
                    "Size",
                    format!("{} × {}", s.fmt_len(w), s.fmt_len(h)),
                ));
        }
    }
    let limit = s.printable_mm();
    let span = s.artwork_span_mm();
    let over = span > limit + 0.5;
    body = body
        .child(view_kit::info_row("Width", s.fmt_len(s.roll_mm)))
        .child(view_kit::info_row("Artwork span", s.fmt_len(span)))
        .child(
            view_kit::info_row("Printable width", format!("≈ {}", s.fmt_len(limit))).help(format!(
                "At the {:.0} mm start margin. Run the travel calibration to unlock 13 in.",
                s.print.margin_mm
            )),
        );
    if over {
        body = body.child(
            view_kit::warn(format!(
                "The artwork spans {} across the film, wider than the printable {}. Narrow the layout or run the travel calibration.",
                s.fmt_len(span),
                s.fmt_len(limit)
            ))
            .key("media-span-warning"),
        );
    }
    body.child(view_kit::group_label("Layout")).child(
        SliderRow::new(
            "spacing",
            "Gap",
            s.spacing_mm,
            0.0..=20.0,
            |s: &mut State, v, done| {
                s.spacing_mm = v.round();
                if done {
                    s.sheet_changed();
                }
            },
        )
        .step(1.0)
        .unit("mm")
        .shown(s.fmt_len(s.spacing_mm))
        .help("Gap between items")
        .build(s, k),
    )
}

// ── menu bar ──────────────────────────────────────────────────────────

/// The in-window menu bar, when the OS shows no native one.
/// Height of the in-window menu bar (Windows and Linux), which is also the
/// window's titlebar band there: the caption buttons are drawn at its right
/// end, the height of Windows' own caption buttons.
pub const MENU_H: f32 = 32.0;

pub fn menu_bar(s: &State, cx: &Cx<State>, k: &Kit, layer: &mut Vec<El>) -> Option<El> {
    let items = crate::menus::items(s, false);
    let bar = rune_kit::native_menu_bar(
        "menubar",
        &items,
        &s.menubar,
        |s: &mut State| &mut s.menubar,
        cx,
        k,
        layer,
    )?;
    // The bar is the window's titlebar here: its empty part moves the
    // window (double-click maximizes), and the caption buttons sit at its
    // right end, so the menus stop short of them.
    let caption = cx.chrome_insets().trailing;
    Some(
        row()
            .key("menubar-row")
            .w_full()
            .h(MENU_H)
            .pl(8.0)
            .pr(8.0 + caption)
            .center_y()
            .fill(c(0x101216))
            .border_sides([0.0, 0.0, 1.0, 0.0], bar_line())
            .window_drag()
            .child(bar),
    )
}

// ── help ──────────────────────────────────────────────────────────────

fn keycaps(keys: &str) -> Vec<String> {
    // "⇧⌘Z" → ["⇧", "⌘", "Z"]; "Esc" stays one cap.
    let mut out: Vec<String> = Vec::new();
    let mut word = String::new();
    for ch in keys.chars().filter(|c| !c.is_whitespace()) {
        if ch.is_ascii_alphabetic() {
            word.push(ch);
        } else {
            if !word.is_empty() {
                out.push(std::mem::take(&mut word));
            }
            out.push(ch.to_string());
        }
    }
    if !word.is_empty() {
        out.push(word);
    }
    out
}

fn shortcut_row(k: &Kit, keys: &str, what: &str) -> El {
    let caps: El = if keys.contains(" / ") || keys.contains(" + ") || keys.chars().count() > 4 {
        value(keys.to_string())
    } else {
        Keybind::new(&keycaps(keys)).keep_case().build(k)
    };
    row()
        .w_full()
        .gap(10.0)
        .py(3.0)
        .center_y()
        .child(label(what.to_string()).grow(1.0).shrink())
        .child(caps)
}

fn shortcuts_body(k: &Kit) -> El {
    let mut cols = row().w_full().gap(28.0);
    let groups = ["File", "Edit", "View", "Tools", "Help"];
    let mut left = col().grow(1.0).shrink().min_w(0.0).gap(2.0);
    let mut right = col().grow(1.0).shrink().min_w(0.0).gap(2.0);
    for (gi, g) in groups.iter().enumerate() {
        let mut sec = col().w_full().gap(2.0).pb(10.0).child(
            text(g.to_uppercase())
                .font(type_::SECTION)
                .color(muted())
                .pb(4.0),
        );
        for (_, keys, what) in SHORTCUTS.iter().filter(|r| r.0 == *g) {
            sec = sec.child(shortcut_row(k, keys, what));
        }
        if gi < 2 {
            left = left.child(sec);
        } else {
            right = right.child(sec);
        }
    }
    cols = cols.child(left).child(right);
    col().w_full().gap(10.0).child(cols).child(label(
        "On Windows and Linux use Ctrl for ⌘. Shortcuts never fire while you type in a field.",
    ))
}

fn about_body(s: &State) -> El {
    col()
        .w_full()
        .gap(8.0)
        .child(value(format!(
            "OpenDTF {}",
            opendtf_protocol::version::long()
        )))
        .child(crate::view_update::about_line(s))
        .child(
            label(
                "An independent DTF RIP and direct USB driver for the M1630 Pro (Epson XP600 head): \
                 sheet layout, non-destructive photo edits, artistic halftones, white underbase \
                 control and printing without the vendor software.",
            )
            .w_full()
            .wrap(),
        )
        .child(label(
            "Free software under the GNU AGPL v3 or later. Source: github.com/Astryx-Labs/opendtf. UI built with Rune.",
        ))
}

fn getting_started_body() -> El {
    let steps = [
        (
            "1  Start the printer",
            "Connect USB and wait for “Ready” (Printer → Start printer runs the start-up again).",
        ),
        (
            "2  Choose the media",
            "Media section: a roll (width, auto or fixed length) or a cut sheet (A4 … 13 × 19).",
        ),
        (
            "3  Add artwork",
            "⌘O or drop PNG, TIFF, JPEG, WebP, GIF, HEIC, SVG or PDF files. Transparent pixels get no ink and no white.",
        ),
        (
            "4  Edit",
            "Adjust (A), Crop (C), Remove background (B), Text (T), Halftone (⌘K). Everything is undoable (⌘Z).",
        ),
        (
            "5  Arrange",
            "Drag, nudge with the arrows, or Auto-nest to pack the media width.",
        ),
        (
            "6  Check & print",
            "Read the Preflight list, look at the White and ink layers, then ⌘P.",
        ),
    ];
    let mut b = col().w_full().gap(10.0);
    for (t, d) in steps {
        b = b.child(
            col()
                .w_full()
                .gap(2.0)
                .child(value(t))
                .child(label(d).w_full().wrap()),
        );
    }
    b
}

pub fn help_dialog(s: &State, k: &Kit, layer: &mut Vec<El>) {
    let Some(h) = s.help else { return };
    let (key, title, desc, body, width) = match h {
        Help::Shortcuts => (
            "help-shortcuts",
            "Keyboard shortcuts",
            "Common RIP and design-app keys.",
            shortcuts_body(k),
            640.0,
        ),
        Help::About => (
            "help-about",
            "About OpenDTF",
            "Open-source DTF printing.",
            about_body(s),
            460.0,
        ),
        Help::Updates => (
            "help-updates",
            "Check for Updates",
            "Asks GitHub for the newest OpenDTF release.",
            crate::view_update::check_body(k),
            420.0,
        ),
        Help::GettingStarted => (
            "help-start",
            "Getting started",
            "From a blank sheet to a print in six steps.",
            getting_started_body(),
            520.0,
        ),
    };
    let footer = row().w_full().px(16.0).py(12.0).justify_end().child(
        Button::new("Done")
            .variant(ButtonVariant::Contrast)
            .on_press(|s: &mut State| s.help = None)
            .build(k)
            .key("help-done"),
    );
    Dialog::new(key, title)
        .description(desc)
        .width(width)
        .fit()
        .body_padded(true)
        .open(true)
        .on_close(|s: &mut State| s.help = None)
        .child(body)
        .footer(footer)
        .build(k, layer);
}
