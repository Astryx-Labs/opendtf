//! The options bar: a slim row under the toolbar with the active tool's most
//! used controls, as in Photoshop. Select / Move: position, size, align,
//! rotate and flip. Text: font, size, alignment, color. Crop:
//! ratio, swap, Clear and Apply. Every control is live and works on the
//! same state as the right panel's (one source of truth, the same undo
//! steps); the bar has its own field widgets so the two never share focus.

use rune::{Cursor, El, Icon, Tx, col, el, row, text};
use rune_kit::{
    Button, ButtonVariant, ControlSize, IconButton, Kit, NumberField, Placement, Popover,
};

use crate::textart::TextAlign;
use crate::view::{QUICK_TIP, c, muted, txt};
use crate::view_edit::{self, CROP_ASPECTS};
use crate::view_kit;
use crate::{FULL, State, Tool, icons};

/// Height of the options bar.
pub const OPTIONS_H: f32 = 36.0;

/// Which set of controls the bar shows for a tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BarKind {
    Select,
    Text,
    Crop,
    /// The tool's name only (its controls live in the right panel).
    Name,
}

/// The controls for `tool`.
pub fn bar_kind(tool: Tool) -> BarKind {
    match tool {
        // The Hand tool shows the same right panel as Select, so the same bar.
        Tool::Select | Tool::Pan => BarKind::Select,
        Tool::Text => BarKind::Text,
        Tool::Crop => BarKind::Crop,
        _ => BarKind::Name,
    }
}

/// Common text sizes for the size menu, in points.
pub const TEXT_SIZES: [f32; 16] = [
    8.0, 10.0, 12.0, 14.0, 18.0, 24.0, 36.0, 48.0, 60.0, 72.0, 96.0, 120.0, 144.0, 200.0, 288.0,
    400.0,
];

/// Crop presets in the bar's menu: "Original" (the artwork's proportions)
/// after Free, then the rail's presets. Index into this list.
pub fn crop_menu() -> Vec<&'static str> {
    let mut v = vec![CROP_ASPECTS[0].0, "Original"];
    v.extend(CROP_ASPECTS.iter().skip(1).map(|a| a.0));
    v
}

/// What the crop ratio menu shows for the current choice.
pub fn crop_choice_label(s: &State) -> String {
    match (s.crop_custom, s.item()) {
        (Some([w, h]), Some(it)) => {
            let orig = it.w_mm / it.h_mm().max(1e-3);
            if (w / h.max(1e-6) - orig).abs() < 1e-3 {
                "Original".into()
            } else {
                format!("{}:{}", trim(w), trim(h))
            }
        }
        (Some([w, h]), None) => format!("{}:{}", trim(w), trim(h)),
        (None, _) => CROP_ASPECTS
            .get(s.crop_aspect)
            .map_or("Free", |a| a.0)
            .to_string(),
    }
}

fn trim(v: f32) -> String {
    let r = (v * 100.0).round() / 100.0;
    if r.fract().abs() < 1e-6 {
        format!("{}", r as i64)
    } else {
        format!("{r}")
    }
}

fn bar_line() -> rune::Color {
    c(0x262a33)
}

fn sep() -> El {
    el().size(1.0, 20.0).fill(c(0x2e333d)).mx(6.0)
}

fn icon_btn(
    k: &Kit,
    key: String,
    ic: &'static Icon,
    help: String,
    enabled: bool,
    pressed: bool,
    f: impl Fn(&mut State) + 'static,
) -> El {
    IconButton::new(ic)
        .variant(rune_kit::IconButtonVariant::Ghost)
        .help(help)
        .disabled(!enabled)
        .pressed(pressed)
        .size_px(28.0, 26.0)
        .on_press(move |s: &mut State| f(s))
        .build(k)
        .help_delay(QUICK_TIP)
        .key(key)
}

/// The options bar for the active tool.
pub fn options_bar(s: &State, k: &Kit, layer: &mut Vec<El>) -> El {
    let tool = s.shown_tool();
    let content = match bar_kind(tool) {
        BarKind::Select => select_bar(s, k),
        BarKind::Text => text_bar(s, k, layer),
        BarKind::Crop => crop_bar(s, k, layer),
        BarKind::Name => row().child(tool_name(tool)),
    };
    row()
        .key("options-bar")
        .w_full()
        .h(OPTIONS_H)
        .px(12.0)
        .gap(4.0)
        .center_y()
        .fill(c(0x17191e))
        .border_sides([0.0, 0.0, 1.0, 0.0], bar_line())
        .child(content)
}

fn tool_name(tool: Tool) -> El {
    text(tool.name())
        .font(view_kit::BODY)
        .color(muted())
        .max_lines(1)
}

// ── Select / Move ─────────────────────────────────────────────────────

fn pos_field(i: usize, name: &'static str, s: &State, k: &Kit) -> El {
    let read_only = s.is_multi() && i >= 2;
    let none = !s.has_selection();
    NumberField::new(&s.bar_fields[i])
        .label(name)
        .prefix(name)
        .suffix(s.unit())
        .range(0.0..=5000.0)
        .step(if s.inch { 0.01 } else { 1.0 })
        .decimals(if s.inch { 2 } else { 0 })
        .scrub(!read_only && !none)
        .read_only(read_only || none)
        .text_style(view_kit::BODY)
        .height(view_kit::CONTROL_H)
        .on_edit(move |s: &mut State| &mut s.bar_fields[i])
        .on_commit(move |s: &mut State, v| s.commit_field(i, v))
        .build(k)
        .w(96.0)
        .key(format!("bar-field-{i}"))
}

fn select_bar(s: &State, k: &Kit) -> El {
    let has = s.has_selection();
    let one = s.item().is_some() && !s.is_multi();
    let locked = s.item().is_none_or(|it| it.aspect_locked()) || s.is_multi();
    let lock = icon_btn(
        k,
        "bar-aspect-lock".into(),
        if locked { &icons::LINK } else { &icons::UNLINK },
        if locked {
            "Proportions locked: click to set width and height freely".into()
        } else {
            "Proportions unlocked: click to lock them".into()
        },
        one,
        !locked,
        |s| s.toggle_aspect_lock(),
    );
    let target = if s.aligns_to_selection() {
        "to the selection"
    } else {
        "to the media"
    };
    let mut aligns = row().gap(0.0).center_y();
    for (n, a) in crate::Align::ALL.into_iter().enumerate() {
        if n == 3 {
            aligns = aligns.child(el().w(4.0));
        }
        let ic: &'static Icon = match a {
            crate::Align::Left => &icons::ALIGN_LEFT,
            crate::Align::HCenter => &icons::ALIGN_HCENTER,
            crate::Align::Right => &icons::ALIGN_RIGHT,
            crate::Align::Top => &icons::ALIGN_TOP,
            crate::Align::VMiddle => &icons::ALIGN_VMIDDLE,
            crate::Align::Bottom => &icons::ALIGN_BOTTOM,
        };
        aligns = aligns.child(icon_btn(
            k,
            format!("bar-align-{n}"),
            ic,
            format!("{} {target}", a.name()),
            has,
            false,
            move |s| s.align(a),
        ));
    }
    let dist = s.can_distribute();
    let need = if dist { "" } else { " (select 3 or more)" };
    let e = s.item().map(|it| it.edits).unwrap_or_default();
    row()
        .gap(4.0)
        .center_y()
        .child(pos_field(0, "X", s, k))
        .child(pos_field(1, "Y", s, k))
        .child(sep())
        .child(pos_field(2, "W", s, k))
        .child(lock)
        .child(pos_field(3, "H", s, k))
        .child(sep())
        .child(aligns)
        .child(icon_btn(
            k,
            "bar-dist-h".into(),
            &icons::DIST_H,
            format!("Distribute horizontally: equal gaps{need}"),
            dist,
            false,
            |s| s.distribute(true),
        ))
        .child(icon_btn(
            k,
            "bar-dist-v".into(),
            &icons::DIST_V,
            format!("Distribute vertically: equal gaps{need}"),
            dist,
            false,
            |s| s.distribute(false),
        ))
        .child(align_to(s))
        .child(sep())
        .child(icon_btn(
            k,
            "bar-forward".into(),
            &icons::BRING_FORWARD,
            "Bring forward (⌘])".into(),
            s.can_restack(1),
            false,
            |s| {
                s.restack(1);
            },
        ))
        .child(icon_btn(
            k,
            "bar-backward".into(),
            &icons::SEND_BACKWARD,
            "Send backward (⌘[)".into(),
            s.can_restack(-1),
            false,
            |s| {
                s.restack(-1);
            },
        ))
        .child(sep())
        .child(icon_btn(
            k,
            "bar-rotate".into(),
            &icons::ROTATE_CW,
            "Rotate 90° clockwise".into(),
            one,
            false,
            |s| s.rotate_selected(),
        ))
        .child(icon_btn(
            k,
            "bar-flip-h".into(),
            &icons::FLIP_H,
            "Flip horizontal".into(),
            one,
            e.flip_h,
            |s| s.edit(|e| e.flip_horizontal()),
        ))
        .child(icon_btn(
            k,
            "bar-flip-v".into(),
            &icons::FLIP_V,
            "Flip vertical".into(),
            one,
            e.flip_v,
            |s| s.edit(|e| e.flip_vertical()),
        ))
}

/// Align to: the selection (two or more items) or the media.
fn align_to(s: &State) -> El {
    let multi = s.is_multi();
    // A fixed width: the segmented control fills its container, and the bar
    // row would otherwise squeeze it until the labels clip.
    el().ml(6.0).w(172.0).child(
        crate::view_kit::Segmented::new(
            "bar-align-to",
            &["Selection", "Media"],
            Some(if multi { s.align_media as usize } else { 1 }),
            |s: &mut State, i| s.align_media = i == 1,
        )
        .help(0, "Align the items to each other (two or more selected)")
        .help(1, "Align each item to the roll or sheet")
        .disabled(0, !multi)
        .build(),
    )
}

// ── Text ──────────────────────────────────────────────────────────────

fn text_bar(s: &State, k: &Kit, layer: &mut Vec<El>) -> El {
    let font = col()
        .w(220.0)
        .child(view_edit::font_popover(s, k, layer, "font-bar", 280.0));
    let size_field = NumberField::new(&s.bar_text_size)
        .label("Font size")
        .suffix("pt")
        .range(4.0..=2000.0)
        .step(1.0)
        .decimals(1)
        .scrub(true)
        .text_style(view_kit::BODY)
        .height(view_kit::CONTROL_H)
        .on_edit(|s: &mut State| &mut s.bar_text_size)
        .on_commit(|s: &mut State, v| match v {
            Some(v) => s.set_text_size(v as f32),
            None => s.sync_text_bar(),
        })
        .build(k)
        .w(78.0)
        .help("Font size".to_string())
        .help_delay(QUICK_TIP)
        .key("bar-text-size");
    let open_sizes = s.open == Some("bar-size");
    let mut sizes = col().w_full().gap(1.0).padding(4.0);
    for (n, &pt) in TEXT_SIZES.iter().enumerate() {
        let on = (s.text.size_pt - pt).abs() < 0.05;
        sizes = sizes.child(menu_row(
            format!("bar-size-{n}"),
            format!("{} pt", trim(pt)),
            on,
            move |s: &mut State| {
                s.open = None;
                s.set_text_size(pt);
            },
        ));
    }
    let size_menu = Popover::new("bar-size")
        .trigger(
            IconButton::new(&icons::CHEVRON)
                .variant(rune_kit::IconButtonVariant::Ghost)
                .help("Common sizes".to_string())
                .size_px(20.0, 26.0)
                .on_press(|s: &mut State| {
                    s.open = if s.open == Some("bar-size") {
                        None
                    } else {
                        Some("bar-size")
                    }
                })
                .build(k)
                .help_delay(QUICK_TIP)
                .key("bar-size-open"),
        )
        .placement(Placement::BottomStart)
        .width(110.0)
        .child(
            col()
                .w_full()
                .max_h(320.0)
                .min_h(0.0)
                .scroll(rune::ScrollSpec {
                    stick_bottom: false,
                })
                .child(sizes),
        )
        .open(open_sizes)
        .on_close(|s: &mut State| s.open = None)
        .build(k, layer);
    let mut aligns = row().gap(0.0).center_y();
    for a in TextAlign::ALL {
        let ic: &'static Icon = match a {
            TextAlign::Left => &icons::TEXT_LEFT,
            TextAlign::Center => &icons::TEXT_CENTER,
            TextAlign::Right => &icons::TEXT_RIGHT,
        };
        aligns = aligns.child(icon_btn(
            k,
            format!("bar-text-align-{a:?}"),
            ic,
            a.name().into(),
            true,
            s.text.align == a,
            move |s| s.set_text_align(a),
        ));
    }
    let open_color = s.open == Some("bar-color");
    let color = Popover::new("bar-color")
        .trigger(
            view_edit::swatch(s.text.color, 20.0)
                .key("bar-color-open")
                .role("button")
                .label("Text color")
                .focusable(true)
                .cursor(Cursor::Pointer)
                .help("Text color".to_string())
                .help_delay(QUICK_TIP)
                .on_press(|s: &mut State| {
                    s.open = if s.open == Some("bar-color") {
                        None
                    } else {
                        Some("bar-color")
                    }
                }),
        )
        .placement(Placement::BottomStart)
        .width(240.0)
        .child(col().padding(8.0).child(view_edit::color_swatches(
            "bar-text-color",
            s.text.color,
            |s, c| {
                s.text.color = c;
                s.text_live("color", true);
            },
        )))
        .open(open_color)
        .on_close(|s: &mut State| s.open = None)
        .build(k, layer);
    // The outline (on/off, width, color) lives in the Text panel, as
    // Photoshop keeps stroke out of its options bar.
    row()
        .gap(4.0)
        .center_y()
        .child(font)
        .child(sep())
        .child(size_field)
        .child(size_menu)
        .child(sep())
        .child(aligns)
        .child(sep())
        .child(color)
}

/// A row in one of the bar's menus.
fn menu_row(key: String, label: String, on: bool, f: impl Fn(&mut State) + 'static) -> El {
    row()
        .key(key)
        .role("option")
        .label(label.clone())
        .w_full()
        .min_h(24.0)
        .px(8.0)
        .radius(4.0)
        .center_y()
        .hover(view_kit::hover())
        .cursor(Cursor::Pointer)
        .child(text(label).font(view_kit::BODY).color(txt()).grow(1.0))
        .child(
            text(if on { "✓" } else { "" })
                .font(view_kit::BODY)
                .color(muted()),
        )
        .on_press(move |s: &mut State| f(s))
}

// ── Crop ──────────────────────────────────────────────────────────────

fn ratio_field(i: usize, name: &'static str, s: &State, k: &Kit) -> El {
    NumberField::new(&s.crop_ratio_fields[i])
        .label(name)
        .prefix(name)
        .range(0.01..=10000.0)
        .step(1.0)
        .decimals(2)
        .read_only(s.item().is_none())
        .text_style(view_kit::BODY)
        .height(view_kit::CONTROL_H)
        .on_edit(move |s: &mut State| &mut s.crop_ratio_fields[i])
        .on_commit(move |s: &mut State, v| s.commit_crop_ratio(i, v))
        .build(k)
        .w(80.0)
        .help(format!("Ratio {name} (empty = free)"))
        .key(format!("bar-ratio-{i}"))
}

fn crop_bar(s: &State, k: &Kit, layer: &mut Vec<El>) -> El {
    let has = s.item().is_some();
    let boxed = s.crop != FULL;
    let open = s.open == Some("bar-crop-ratio");
    let choice = crop_choice_label(s);
    let mut menu = col().w_full().gap(1.0).padding(4.0);
    for (n, name) in crop_menu().into_iter().enumerate() {
        let on = name == choice;
        menu = menu.child(menu_row(
            format!("bar-crop-{n}"),
            name.to_string(),
            on,
            move |s: &mut State| {
                s.open = None;
                apply_crop_menu(s, n);
            },
        ));
    }
    let trigger = view_kit::select_button("bar-crop-ratio-open", &choice, open)
        .on_press(|s: &mut State, _: &mut Tx| {
            s.open = if s.open == Some("bar-crop-ratio") {
                None
            } else {
                Some("bar-crop-ratio")
            }
        })
        .help("Crop ratio".to_string())
        .help_delay(QUICK_TIP);
    let ratio = Popover::new("bar-crop-ratio")
        .trigger(col().w(110.0).child(trigger))
        .placement(Placement::BottomStart)
        .width(140.0)
        .child(menu)
        .open(open)
        .on_close(|s: &mut State| s.open = None)
        .build(k, layer);
    row()
        .gap(4.0)
        .center_y()
        .child(ratio)
        .child(ratio_field(0, "W", s, k))
        .child(icon_btn(
            k,
            "bar-crop-swap".into(),
            &icons::SWAP,
            "Swap width and height".into(),
            has,
            false,
            |s| s.swap_crop_ratio(),
        ))
        .child(ratio_field(1, "H", s, k))
        .child(sep())
        .child(
            Button::new("Clear")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .disabled(!boxed)
                .help("Back to the whole artwork".to_string())
                .on_press(|s: &mut State| {
                    s.crop = FULL;
                    s.crop_custom = None;
                    s.crop_aspect = 0;
                    s.sync_crop_fields();
                })
                .build(k)
                .key("bar-crop-clear"),
        )
        .child(
            Button::new("Apply")
                .variant(ButtonVariant::Contrast)
                .control_size(ControlSize::Small)
                .disabled(!boxed)
                .help("Crop to the box (undoable)".to_string())
                .on_press(|s: &mut State| s.apply_crop())
                .build(k)
                .key("bar-crop-apply"),
        )
}

/// The crop menu's entry `n` (see [`crop_menu`]).
pub fn apply_crop_menu(s: &mut State, n: usize) {
    match n {
        0 => s.set_crop_aspect(0),
        1 => s.set_crop_original(),
        n => s.set_crop_aspect(n - 1),
    }
}
