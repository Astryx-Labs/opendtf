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
use crate::textart::FONTS;
use crate::view::{RULER, c, label, muted, txt, value};
use crate::view_kit::{self, SliderRow};
use crate::{FULL, Gesture, Help, State, Tool, clamp_crop};

fn bar_fill() -> Color {
    c(0x17191e)
}
fn bar_line() -> Color {
    c(0x262a33)
}
pub(crate) fn hex(rgb: [u8; 3]) -> String {
    format!("#{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2])
}
fn rgb_color(rgb: [u8; 3]) -> Color {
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

fn adjust_panel(s: &State, k: &Kit) -> Vec<El> {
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
        crate::view_tools::replace_group(s, k),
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
                            None => "Nothing cleared yet",
                        })),
                ),
        )
        .child(view_kit::note(if wand {
            "Click the artwork: the connected area of that color is cleared (no ink, no white)."
        } else {
            "Click the artwork to pick the color to clear. Cleared pixels get no ink and no white."
        }));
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
            .build(s, k),
        )
        .child(view_kit::switch_row(
            k,
            "bg-solid",
            "Solid edges",
            Some("Fully opaque or fully clear: no speckled white around soft edges"),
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
    }
    .child(view_kit::note(
        "Choke shrinks the opaque area; feather softens its edge inward. Solid edges keeps pixels at or above the cutoff opacity and clears the rest (lower keeps more of a shadow or glow). Restore (top) brings the background back.",
    ));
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
    let boxed = s.crop != FULL;
    let names: Vec<&str> = CROP_ASPECTS.iter().map(|a| a.0).collect();
    let bx = view_kit::rows()
        .child(pair(crop_field(0, "X", s, k), crop_field(1, "Y", s, k)))
        .child(pair(crop_field(2, "W", s, k), crop_field(3, "H", s, k)))
        .child(view_kit::note(
            "Drag the handles on the artwork, or type the box. Enter applies; Esc cancels.",
        ));
    let aspect = view_kit::rows().child(
        view_kit::Segmented::new(
            "crop-aspect",
            &names,
            Some(s.crop_aspect),
            |s: &mut State, i| s.set_crop_aspect(i),
        )
        .build(),
    );
    let actions = row()
        .w_full()
        .gap(8.0)
        .child(wide_button(
            Button::new("Cancel")
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Small)
                .disabled(!boxed)
                .on_press(|s: &mut State| {
                    s.crop = FULL;
                    s.sync_crop_fields();
                })
                .build(k),
        ))
        .child(wide_button(
            Button::new("Apply crop")
                .variant(ButtonVariant::Contrast)
                .control_size(ControlSize::Small)
                .disabled(!boxed)
                .help("Crop to the box (undoable)".to_string())
                .on_press(|s: &mut State| s.apply_crop())
                .build(k),
        ));
    vec![
        group(s, "Box", None, bx),
        group(s, "Aspect", None, aspect),
        actions_bar(actions),
    ]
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
                .child(view_kit::value(hex(bg.color))),
        )
        .child(view_kit::note(
            "Click the artwork to pick a color for Remove background.",
        ))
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

pub(crate) const TEXT_COLORS: [[u8; 3]; 8] = [
    [255, 255, 255],
    [0, 0, 0],
    [220, 40, 60],
    [249, 214, 0],
    [0, 168, 230],
    [224, 0, 140],
    [40, 170, 90],
    [255, 140, 0],
];

fn text_panel(s: &State, k: &Kit, layer: &mut Vec<El>) -> Vec<El> {
    let opts: Vec<view_kit::Opt> = FONTS
        .iter()
        .map(|f| view_kit::Opt::new(f.0, None))
        .collect();
    let font = view_kit::select_row(
        s,
        k,
        layer,
        "font",
        "Font",
        &opts,
        s.text.font.min(FONTS.len() - 1),
        |s: &mut State, i, _: &mut Tx| s.text.font = i,
    );
    let mut swatches = row().gap(6.0).center_y();
    for (n, col_) in TEXT_COLORS.iter().enumerate() {
        let picked = s.text.color == *col_;
        swatches = swatches.child(
            swatch(*col_, 20.0)
                .key(format!("text-color-{n}"))
                .role("button")
                .label(hex(*col_))
                .focusable(true)
                .border(
                    if picked { 2.0 } else { 1.0 },
                    if picked { c(0x4c8dff) } else { c(0x4a505c) },
                )
                .cursor(Cursor::Pointer)
                .on_press(move |s: &mut State| s.text.color = TEXT_COLORS[n]),
        );
    }
    let is_text = s.item().is_some_and(|it| it.text.is_some());
    let input = TextInput::new(&s.text_edit)
        .placeholder("Type your text")
        .label("Text")
        .on_edit(|s: &mut State| &mut s.text_edit)
        .on_action(|s: &mut State, _: &mut Tx| s.add_text())
        .width(None)
        .build(k)
        .w_full();
    let body = view_kit::rows()
        .child(input)
        .child(font)
        .child(
            SliderRow::new(
                "text-size",
                "Size",
                s.text.size_pt,
                8.0..=400.0,
                |s: &mut State, v, _| s.text.size_pt = v,
            )
            .step(1.0)
            .unit("pt")
            .build(s, k),
        )
        .child(view_kit::control_row("Color", swatches))
        .child(view_kit::note(format!(
            "Rendered at {:.0} dpi with a clear background; prints like any artwork.",
            crate::textart::TEXT_DPI
        )));
    let mut actions = row().w_full().gap(8.0);
    if is_text {
        actions = actions.child(wide_button(
            Button::new("Update selected")
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Small)
                .help("Re-draw the selected text item with these settings".to_string())
                .on_press(|s: &mut State| s.update_text())
                .build(k),
        ));
    }
    actions = actions.child(wide_button(
        Button::new("Add text")
            .variant(ButtonVariant::Contrast)
            .control_size(ControlSize::Small)
            .on_press(|s: &mut State| s.add_text())
            .build(k),
    ));
    vec![group(s, "Text", None, body), actions_bar(actions)]
}

fn halftone_panel(s: &State, k: &Kit) -> Vec<El> {
    let h = s.halftone;
    let halftoned = s.item().is_some_and(|it| it.halftone.is_some());
    let apply_help = if s.item().is_none() {
        "Select an artwork first"
    } else if s.halftoning() {
        "Halftoning…"
    } else if halftoned {
        "Re-apply to the original artwork with these settings"
    } else {
        "Halftone the selected artwork"
    };
    let body = view_kit::rows()
        .child(view_kit::segmented_row(
            "Pattern",
            view_kit::Segmented::new(
                "ht-pattern",
                &["Dots", "Lines", "Cross", "Grid"],
                Some(h.pattern),
                |s: &mut State, i| s.halftone.pattern = i,
            ),
        ))
        .child(
            SliderRow::new(
                "lpi",
                "Frequency",
                h.lpi,
                10.0..=65.0,
                |s: &mut State, v, _| s.halftone.lpi = v,
            )
            .step(1.0)
            .unit("lpi")
            .help("Lines per inch")
            .build(s, k),
        )
        .child(
            SliderRow::new(
                "angle",
                "Angle",
                h.angle,
                0.0..=90.0,
                |s: &mut State, v, _| s.halftone.angle = v,
            )
            .step(1.0)
            .unit("°")
            .build(s, k),
        )
        .child(view_kit::switch_row(
            k,
            "ht-knockout",
            "Knock out",
            Some("The shirt shows between the dots"),
            h.knockout,
            |s: &mut State| s.halftone.knockout = !s.halftone.knockout,
        ));
    let mut actions = row().w_full().gap(8.0);
    if halftoned {
        actions = actions.child(wide_button(
            Button::new("Revert")
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Small)
                .disabled(s.halftoning())
                .help("Put the original artwork back".to_string())
                .on_press(|s: &mut State| s.revert_halftone())
                .build(k),
        ));
    }
    actions = actions.child(wide_button(
        Button::new(if s.halftoning() {
            "Applying…"
        } else {
            "Apply halftone"
        })
        .variant(ButtonVariant::Contrast)
        .control_size(ControlSize::Small)
        .disabled(s.item().is_none() || s.halftoning())
        .help(apply_help.to_string())
        .on_press(|s: &mut State| s.apply_halftone())
        .build(k),
    ));
    vec![
        group(s, "Pattern", halftoned.then(|| "applied".to_string()), body),
        actions_bar(actions),
    ]
}

/// A panel's action buttons, padded like a section body.
fn actions_bar(actions: El) -> El {
    col()
        .w_full()
        .px(view_kit::PAD)
        .py(12.0)
        .gap(8.0)
        .child(actions)
}

/// What the header's reset button says for a tool (None = no reset).
fn reset_label(t: Tool) -> Option<&'static str> {
    match t {
        Tool::Adjust => Some("Reset"),
        Tool::RemoveBg | Tool::Wand => Some("Restore"),
        Tool::Crop => Some("Clear crop"),
        Tool::Halftone => Some("Revert"),
        _ => None,
    }
}

/// The panel header: tool, artwork, Reset, Done, and the work status.
fn panel_header(s: &State, k: &Kit) -> El {
    let it = s.item();
    let resettable = s.can_reset_tool();
    let status = if s.item().is_none() {
        String::new()
    } else if s.applying() {
        match s.live_ms {
            Some(ms) => format!("Live preview {ms:.0} ms · full resolution next"),
            None => "Applying…".into(),
        }
    } else if s.rendering() {
        "Rendering the print preview…".into()
    } else {
        "Up to date · non-destructive".into()
    };
    col()
        .key("edit-header")
        .w_full()
        .gap(2.0)
        .px(view_kit::PAD)
        .pt(10.0)
        .pb(10.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], view_kit::line())
        .child(
            row()
                .w_full()
                .gap(6.0)
                .center_y()
                .child(
                    text(s.tool.name())
                        .font(type_::TITLE)
                        .color(txt())
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .max_lines(1),
                )
                .children(reset_label(s.tool).map(|t| {
                    Button::new(t)
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Small)
                        .disabled(!resettable)
                        .on_press(|s: &mut State| s.reset_tool())
                        .build(k)
                        .key("edit-reset")
                }))
                .child(
                    Button::new("Done")
                        .variant(ButtonVariant::Contrast)
                        .control_size(ControlSize::Small)
                        .help("Back to the select tool and the print settings (Esc)".to_string())
                        .on_press(|s: &mut State| s.set_tool(Tool::Select))
                        .build(k)
                        .key("edit-done"),
                ),
        )
        .child(match it {
            Some(it) => view_kit::value(it.name.clone()).max_lines(1),
            None => view_kit::label("Select an artwork on the sheet first."),
        })
        .children((!status.is_empty()).then(|| {
            text(status)
                .font(view_kit::CAPTION)
                .color(muted())
                .max_lines(1)
        }))
}

/// The right panel while an editing tool is active: the tool's controls in
/// collapsible groups under a header with Reset and Done.
pub fn edit_panel(s: &State, k: &Kit, layer: &mut Vec<El>) -> El {
    let groups = match s.tool {
        Tool::Adjust => adjust_panel(s, k),
        Tool::Crop => crop_panel(s, k),
        Tool::RemoveBg => bg_panel(s, k, false),
        Tool::Wand => bg_panel(s, k, true),
        Tool::Eyedropper => eyedropper_panel(s, k),
        Tool::Text => text_panel(s, k, layer),
        Tool::Halftone => halftone_panel(s, k),
        Tool::Select | Tool::Pan => Vec::new(),
    };
    // Text and halftone don't need a selection to show their controls.
    let needs_item = !matches!(s.tool, Tool::Text | Tool::Halftone | Tool::Eyedropper);
    let mut body = col().w_full().child(crate::view_preview::preview_panel(s));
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
        .child(panel_header(s, k))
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
        .child(view_kit::note(format!(
            "Printable width ≈ {} at the {:.0} mm margin; run the travel calibration to unlock 13 in.",
            s.fmt_len(limit),
            s.print.margin_mm,
        )));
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
    body.child(view_kit::group_label("Layout"))
        .child(
            SliderRow::new(
                "spacing",
                "Gap",
                s.spacing_mm,
                0.0..=20.0,
                |s: &mut State, v, _| s.spacing_mm = v.round(),
            )
            .step(1.0)
            .unit("mm")
            .shown(s.fmt_len(s.spacing_mm))
            .help("Gap between items")
            .build(s, k),
        )
        .child(
            row().w_full().justify_end().child(
                Button::new("Auto-nest all")
                    .variant(ButtonVariant::Outline)
                    .control_size(ControlSize::Small)
                    .disabled(s.items.len() < 2)
                    .help(
                        "Pack every item onto the least film (Edit → Auto-nest… for options)"
                            .to_string(),
                    )
                    .on_press(|s: &mut State| s.auto_nest())
                    .build(k),
            ),
        )
}

// ── menu bar ──────────────────────────────────────────────────────────

/// The in-window menu bar, when the OS shows no native one.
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
    Some(
        row()
            .key("menubar-row")
            .w_full()
            .px(8.0)
            .center_y()
            .fill(c(0x101216))
            .border_sides([0.0, 0.0, 1.0, 0.0], bar_line())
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

fn about_body() -> El {
    col()
        .w_full()
        .gap(8.0)
        .child(value(format!("OpenDTF {}", env!("CARGO_PKG_VERSION"))))
        .child(
            label(
                "A clean-room DTF RIP and direct USB driver for the M1630 Pro (Epson XP600 head): \
                 sheet layout, non-destructive photo edits, artistic halftones, white underbase \
                 control and printing without the vendor software.",
            )
            .w_full()
            .wrap(),
        )
        .child(label(
            "Open source under the Apache License 2.0. UI built with Rune.",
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
            about_body(),
            460.0,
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
