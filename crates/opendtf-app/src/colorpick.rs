//! A Photoshop-style color picker: a saturation/brightness square and a hue
//! strip, New / Current, H S B, R G B and hex fields, an eyedropper that
//! samples the artwork, the preset, recent and saved swatches, and what the
//! color prints as (C M Y K through the active color settings).
//!
//! One component serves every color in the app: [`ColorTarget`] names what
//! the picker edits, and [`color_well`] draws the swatch that opens it.

use std::cell::RefCell;

use rune::TextEdit;
use rune::{Cursor, Drag, El, Phase, SurfaceFit, Tx, col, el, row};
use rune_kit::{Kit, NumberField, Placement, Popover, TextInput};

use crate::view::{QUICK_TIP, c, muted, txt};
use crate::view_kit;
use crate::{State, edit, icons, tools::Pick};

/// What the picker edits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorTarget {
    /// The text's fill.
    TextFill,
    /// The text's outline.
    TextStroke,
    /// The selected item's knockout garment color.
    Knockout,
    /// The preview's garment (the sheet shown on a shirt color).
    Garment,
    /// The customer proof's shirt.
    Proof,
    /// The color a color replace turns the picked color into.
    ReplaceTo,
}

impl ColorTarget {
    pub fn name(self) -> &'static str {
        match self {
            ColorTarget::TextFill => "Text color",
            ColorTarget::TextStroke => "Outline color",
            ColorTarget::Knockout => "Shirt color",
            ColorTarget::Garment => "Garment color",
            ColorTarget::Proof => "Shirt color",
            ColorTarget::ReplaceTo => "Replace with",
        }
    }
}

/// Recent colors kept (newest first).
pub const RECENT_MAX: usize = 10;
/// Saved swatches kept.
pub const SWATCHES_MAX: usize = 24;

/// Preset quick picks (the earlier swatch row).
pub const PRESETS: [[u8; 3]; 8] = [
    [255, 255, 255],
    [0, 0, 0],
    [220, 40, 40],
    [255, 210, 0],
    [0, 168, 230],
    [224, 0, 140],
    [40, 170, 90],
    [255, 140, 0],
];

/// The open picker.
#[derive(Debug, Clone, PartialEq)]
pub struct Picker {
    pub target: ColorTarget,
    /// The color when the picker opened ("Current"; a click reverts to it).
    pub current: [u8; 3],
    /// Hue 0..360, saturation and brightness 0..1. Kept as floats so the
    /// hue survives grays and black.
    pub h: f32,
    pub s: f32,
    pub v: f32,
}

// ── conversions ───────────────────────────────────────────────────────

/// HSB (hue in degrees, saturation and brightness 0..1) to 8-bit RGB.
pub fn hsv_to_rgb(h: f32, s: f32, v: f32) -> [u8; 3] {
    let h = h.rem_euclid(360.0) / 60.0;
    let (s, v) = (s.clamp(0.0, 1.0), v.clamp(0.0, 1.0));
    let c = v * s;
    let x = c * (1.0 - (h % 2.0 - 1.0).abs());
    let (r, g, b) = match h as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = v - c;
    [r, g, b].map(|t| ((t + m) * 255.0).round().clamp(0.0, 255.0) as u8)
}

/// 8-bit RGB to HSB. Grays have no hue: `hue_hint` is kept for them.
pub fn rgb_to_hsv(rgb: [u8; 3], hue_hint: f32) -> (f32, f32, f32) {
    let [r, g, b] = rgb.map(|v| v as f32 / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let v = max;
    let s = if max > 0.0 { d / max } else { 0.0 };
    let h = if d <= f32::EPSILON {
        hue_hint
    } else if max == r {
        60.0 * ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    (h.rem_euclid(360.0), s, v)
}

/// "#RRGGBB".
pub fn to_hex(rgb: [u8; 3]) -> String {
    format!("#{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2])
}

/// A hex color: 3 or 6 digits, with or without "#", spaces ignored.
pub fn parse_hex(t: &str) -> Option<[u8; 3]> {
    let t = t.trim().trim_start_matches('#').trim();
    let digits: Vec<u8> = t
        .chars()
        .map(|ch| ch.to_digit(16).map(|d| d as u8))
        .collect::<Option<_>>()?;
    match digits.len() {
        3 => Some([digits[0] * 17, digits[1] * 17, digits[2] * 17]),
        6 => Some([
            digits[0] * 16 + digits[1],
            digits[2] * 16 + digits[3],
            digits[4] * 16 + digits[5],
        ]),
        _ => None,
    }
}

/// `list` with `rgb` first, no duplicates, at most `max` long.
pub fn push_front(list: &mut Vec<[u8; 3]>, rgb: [u8; 3], max: usize) {
    list.retain(|c| *c != rgb);
    list.insert(0, rgb);
    list.truncate(max);
}

// ── state ─────────────────────────────────────────────────────────────

impl State {
    /// The color `target` has now.
    pub fn target_color(&self, target: ColorTarget) -> [u8; 3] {
        match target {
            ColorTarget::TextFill => self.text.color,
            ColorTarget::TextStroke => self.text.stroke_color,
            ColorTarget::Knockout => self.shirt().unwrap_or(opendtf_rip::knockout::BLACK),
            ColorTarget::Garment => self.print.garment.unwrap_or([0, 0, 0]),
            ColorTarget::Proof => self.proof.shirt,
            ColorTarget::ReplaceTo => self
                .item()
                .and_then(|it| it.edits.color_replace)
                .and_then(|r| r.to)
                .unwrap_or([255, 255, 255]),
        }
    }

    /// Open (or close, when it's already open there) the picker for `target`.
    pub fn toggle_picker(&mut self, target: ColorTarget) {
        if self.picker.as_ref().is_some_and(|p| p.target == target) {
            self.close_picker();
            return;
        }
        let rgb = self.target_color(target);
        let (h, s, v) = rgb_to_hsv(rgb, 0.0);
        self.picker = Some(Picker {
            target,
            current: rgb,
            h,
            s,
            v,
        });
        self.sync_picker_fields();
    }

    pub fn close_picker(&mut self) {
        self.picker = None;
        if matches!(self.tools.pick, Pick::Color(_)) {
            self.tools.pick = Pick::None;
        }
    }

    /// The picker's color.
    pub fn picker_rgb(&self) -> Option<[u8; 3]> {
        self.picker.as_ref().map(|p| hsv_to_rgb(p.h, p.s, p.v))
    }

    /// Show the picker's color in its fields (unless one is being typed in).
    pub fn sync_picker_fields(&mut self) {
        let Some(p) = self.picker.clone() else { return };
        let rgb = hsv_to_rgb(p.h, p.s, p.v);
        let vals = [
            p.h.round() as f64,
            (p.s * 100.0).round() as f64,
            (p.v * 100.0).round() as f64,
            rgb[0] as f64,
            rgb[1] as f64,
            rgb[2] as f64,
        ];
        for (f, v) in self.picker_fields.iter_mut().zip(vals) {
            if !f.is_focused() && !f.is_scrubbing() {
                f.set_value(Some(v));
            }
        }
        if !self.picker_hex_focused {
            self.picker_hex = TextEdit::new(to_hex(rgb));
        }
    }

    /// Set the picker from HSB (a square or strip drag), applying it to the
    /// target live; `done` ends the gesture (one undo step per drag).
    pub fn picker_set_hsv(&mut self, h: f32, s: f32, v: f32, done: bool) {
        let Some(p) = self.picker.as_mut() else {
            return;
        };
        (p.h, p.s, p.v) = (h.rem_euclid(360.0), s.clamp(0.0, 1.0), v.clamp(0.0, 1.0));
        let (target, rgb) = (p.target, hsv_to_rgb(p.h, p.s, p.v));
        self.sync_picker_fields();
        self.apply_color(target, rgb, done);
    }

    /// Set the picker to an RGB color (a field, hex, swatch or sample).
    pub fn picker_set_rgb(&mut self, rgb: [u8; 3]) {
        let Some(p) = self.picker.as_mut() else {
            return;
        };
        let (h, s, v) = rgb_to_hsv(rgb, p.h);
        (p.h, p.s, p.v) = (h, s, v);
        let target = p.target;
        self.sync_picker_fields();
        self.apply_color(target, rgb, true);
    }

    /// A field committed: 0 H, 1 S, 2 B, 3 R, 4 G, 5 B.
    pub fn picker_field(&mut self, i: usize, v: Option<f64>) {
        let (Some(p), Some(v)) = (self.picker.clone(), v) else {
            self.sync_picker_fields();
            return;
        };
        let v = v as f32;
        match i {
            0 => self.picker_set_hsv(v, p.s, p.v, true),
            1 => self.picker_set_hsv(p.h, v / 100.0, p.v, true),
            2 => self.picker_set_hsv(p.h, p.s, v / 100.0, true),
            _ => {
                let mut rgb = hsv_to_rgb(p.h, p.s, p.v);
                rgb[i - 3] = v.round().clamp(0.0, 255.0) as u8;
                self.picker_set_rgb(rgb);
            }
        }
    }

    /// The hex field committed (Enter or leaving it).
    pub fn picker_hex_commit(&mut self) {
        self.picker_hex_focused = false;
        match parse_hex(&self.picker_hex.text) {
            Some(rgb) => self.picker_set_rgb(rgb),
            None => self.sync_picker_fields(),
        }
    }

    /// Apply `rgb` to `target`. Live gestures (`done` false) group into one
    /// undo step; a finished pick goes into the recent colors.
    pub fn apply_color(&mut self, target: ColorTarget, rgb: [u8; 3], done: bool) {
        match target {
            ColorTarget::TextFill => {
                self.text.color = rgb;
                self.text_live("color", done);
            }
            ColorTarget::TextStroke => {
                self.text.stroke_color = rgb;
                self.text_live("stroke-color", done);
            }
            ColorTarget::Knockout => self.set_shirt_live(Some(rgb), done),
            ColorTarget::Garment => {
                self.set_garment(Some(rgb));
                if done {
                    self.remember_shirt(rgb);
                }
            }
            ColorTarget::Proof => self.set_proof_shirt(rgb, done),
            ColorTarget::ReplaceTo => self.edit_live(done, |e| {
                if let Some(r) = &mut e.color_replace {
                    r.to = Some(rgb);
                }
            }),
        }
        if done {
            let mut recent = self.prefs.prefs.recent_colors.clone();
            push_front(&mut recent, rgb, RECENT_MAX);
            if recent != self.prefs.prefs.recent_colors {
                self.set_prefs(|p| p.recent_colors = recent);
            }
        }
    }

    /// Save the picker's color as a swatch.
    pub fn add_swatch(&mut self) {
        let Some(rgb) = self.picker_rgb() else { return };
        let mut sw = self.prefs.prefs.swatches.clone();
        if sw.contains(&rgb) {
            return;
        }
        sw.push(rgb);
        if sw.len() > SWATCHES_MAX {
            sw.remove(0);
        }
        self.set_prefs(|p| p.swatches = sw);
    }

    /// Remove a saved swatch.
    pub fn remove_swatch(&mut self, rgb: [u8; 3]) {
        let mut sw = self.prefs.prefs.swatches.clone();
        sw.retain(|c| *c != rgb);
        self.set_prefs(|p| p.swatches = sw);
    }

    /// Arm (or disarm) the eyedropper: the next click on the artwork picks.
    pub fn toggle_picker_dropper(&mut self) {
        let Some(t) = self.picker.as_ref().map(|p| p.target) else {
            return;
        };
        self.tools.pick = if self.tools.pick == Pick::Color(t) {
            Pick::None
        } else {
            Pick::Color(t)
        };
    }

    /// The eyedropper's click on item `i` at `(u, v)`: the artwork's color
    /// there (for a knockout, the artwork without the knockout itself).
    pub fn picker_sample(&mut self, i: usize, u: f32, v: f32) {
        let Pick::Color(target) = self.tools.pick else {
            return;
        };
        self.tools.pick = Pick::None;
        let Some(it) = self.items.get(i) else { return };
        // Edits of the item itself sample the artwork without that edit, so
        // a re-pick finds the original color.
        let rgb = match target {
            ColorTarget::Knockout | ColorTarget::ReplaceTo => {
                let mut e = it.edits;
                if target == ColorTarget::Knockout {
                    e.knockout = None;
                } else {
                    e = e.without_color_replace();
                }
                edit::sample(&edit::apply_scaled(&it.proxy, &e, it.proxy_scale()), u, v)
            }
            _ => edit::sample(&it.image, u, v),
        };
        let Some(rgb) = rgb else { return };
        if matches!(target, ColorTarget::Knockout | ColorTarget::ReplaceTo) {
            self.select(Some(i));
        }
        if self.picker.as_ref().is_none_or(|p| p.target != target) {
            self.toggle_picker(target);
        }
        self.picker_set_rgb(rgb);
        self.message = Some(format!("Picked {}.", to_hex(rgb)));
    }
}

// ── view ──────────────────────────────────────────────────────────────

const SQ_W: f32 = 236.0;
const SQ_H: f32 = 160.0;
const STRIP_W: f32 = 16.0;
/// Generated image sizes (shown scaled).
const SQ_PX: u32 = 64;

thread_local! {
    static SQUARE: RefCell<Option<(u16, rune::Pixels)>> = const { RefCell::new(None) };
    static STRIP: RefCell<Option<rune::Pixels>> = const { RefCell::new(None) };
}

/// The saturation/brightness square for hue `h` (cached per whole degree).
fn square_pixels(h: f32) -> rune::Pixels {
    let key = h.round() as u16 % 360;
    SQUARE.with(|c| {
        if let Some((k, p)) = c.borrow().as_ref()
            && *k == key
        {
            return p.clone();
        }
        let mut data = Vec::with_capacity((SQ_PX * SQ_PX * 4) as usize);
        for y in 0..SQ_PX {
            for x in 0..SQ_PX {
                let s = x as f32 / (SQ_PX - 1) as f32;
                let v = 1.0 - y as f32 / (SQ_PX - 1) as f32;
                let [r, g, b] = hsv_to_rgb(key as f32, s, v);
                data.extend_from_slice(&[r, g, b, 255]);
            }
        }
        let p = rune::Pixels::from_rgba(SQ_PX, SQ_PX, data);
        *c.borrow_mut() = Some((key, p.clone()));
        p
    })
}

/// The hue strip, red at the top through the spectrum back to red.
fn strip_pixels() -> rune::Pixels {
    STRIP.with(|c| {
        if let Some(p) = c.borrow().as_ref() {
            return p.clone();
        }
        let h = 180u32;
        let mut data = Vec::with_capacity((h * 4) as usize);
        for y in 0..h {
            let [r, g, b] = hsv_to_rgb(360.0 * y as f32 / (h - 1) as f32, 1.0, 1.0);
            data.extend_from_slice(&[r, g, b, 255]);
        }
        let p = rune::Pixels::from_rgba(1, h, data);
        *c.borrow_mut() = Some(p.clone());
        p
    })
}

fn sw(rgb: [u8; 3], size: f32) -> El {
    crate::view_edit::swatch(rgb, size)
}

/// A swatch that sets the picker's color.
fn pick_swatch(key: String, rgb: [u8; 3], on: bool) -> El {
    sw(rgb, 18.0)
        .key(key)
        .role("button")
        .label(to_hex(rgb))
        .focusable(true)
        .border(
            if on { 2.0 } else { 1.0 },
            if on { c(0x4c8dff) } else { c(0x4a505c) },
        )
        .cursor(Cursor::Pointer)
        .help(to_hex(rgb))
        .help_delay(QUICK_TIP)
        .on_press(move |s: &mut State| s.picker_set_rgb(rgb))
}

fn field(s: &State, k: &Kit, i: usize, name: &'static str, max: f64, unit: &'static str) -> El {
    NumberField::new(&s.picker_fields[i])
        .label(name)
        .prefix(name)
        .suffix(unit)
        .range(0.0..=max)
        .step(1.0)
        .decimals(0)
        .scrub(true)
        .text_style(view_kit::BODY)
        .height(view_kit::CONTROL_H)
        .on_edit(move |s: &mut State| &mut s.picker_fields[i])
        .on_commit(move |s: &mut State, v| s.picker_field(i, v))
        .build(k)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .key(format!("picker-field-{i}"))
}

/// The picker's body.
fn picker_body(s: &State, k: &Kit, p: &Picker) -> El {
    let rgb = hsv_to_rgb(p.h, p.s, p.v);
    // Saturation / brightness square.
    let ring = el()
        .absolute(p.s * SQ_W - 7.0, (1.0 - p.v) * SQ_H - 7.0)
        .size(14.0, 14.0)
        .radius(7.0)
        .border(
            2.0,
            if p.v > 0.6 && p.s < 0.4 {
                c(0x111317)
            } else {
                c(0xffffff)
            },
        );
    let square = el()
        .key("picker-square")
        .size(SQ_W, SQ_H)
        .radius(4.0)
        .clip_rounded(4.0)
        .pixels_fit(&square_pixels(p.h), SurfaceFit::Fill)
        .cursor(Cursor::Crosshair)
        .child(ring)
        .on_drag(|s: &mut State, d: &mut Drag, _: &mut Tx| {
            let Some(p) = s.picker.clone() else { return };
            let sat = (d.x / d.w.max(1.0)).clamp(0.0, 1.0);
            let val = 1.0 - (d.y / d.h.max(1.0)).clamp(0.0, 1.0);
            s.picker_set_hsv(p.h, sat, val, d.phase == Phase::Up);
        });
    let marker = el()
        .absolute(-2.0, p.h / 360.0 * SQ_H - 3.0)
        .size(STRIP_W + 4.0, 6.0)
        .radius(3.0)
        .border(2.0, c(0xffffff));
    let strip = el()
        .key("picker-hue")
        .size(STRIP_W, SQ_H)
        .radius(3.0)
        .pixels_fit(&strip_pixels(), SurfaceFit::Fill)
        .cursor(Cursor::Pointer)
        .child(marker)
        .on_drag(|s: &mut State, d: &mut Drag, _: &mut Tx| {
            let Some(p) = s.picker.clone() else { return };
            let h = 360.0 * (d.y / d.h.max(1.0)).clamp(0.0, 0.9999);
            s.picker_set_hsv(h, p.s, p.v, d.phase == Phase::Up);
        });
    // New / Current, eyedropper.
    let current = p.current;
    let new_cur = col()
        .w(44.0)
        .child(sw(rgb, 44.0).h(22.0).radius(0.0).help("New".to_string()))
        .child(
            sw(current, 44.0)
                .h(22.0)
                .radius(0.0)
                .key("picker-current")
                .role("button")
                .label("Current color: click to go back to it")
                .cursor(Cursor::Pointer)
                .help("Current: click to go back to it".to_string())
                .on_press(move |s: &mut State| s.picker_set_rgb(current)),
        )
        .radius(4.0)
        .clip_rounded(4.0)
        .border(1.0, c(0x4a505c));
    let armed = s.tools.pick == Pick::Color(p.target);
    let dropper = row()
        .key("picker-dropper")
        .role("button")
        .label("Pick a color from the artwork")
        .size(32.0, 30.0)
        .radius(6.0)
        .center()
        .fill(if armed { c(0x4c8dff) } else { c(0x262b35) })
        .hover_fill(if armed { c(0x5b97ff) } else { c(0x303644) })
        .cursor(Cursor::Pointer)
        .child(rune::icon(&icons::DROPPER, 16.0).color(txt()))
        .help(if armed {
            "Click the artwork to pick its color (Esc cancels)".to_string()
        } else {
            "Pick a color from the artwork".to_string()
        })
        .help_delay(QUICK_TIP)
        .on_press(|s: &mut State| s.toggle_picker_dropper());
    let hex = TextInput::new(&s.picker_hex)
        .label("Hex color")
        .placeholder("#RRGGBB")
        .on_edit(|s: &mut State| {
            s.picker_hex_focused = true;
            &mut s.picker_hex
        })
        .on_action(|s: &mut State, _: &mut Tx| s.picker_hex_commit())
        .on_blur(|s: &mut State, _: &mut Tx| s.picker_hex_commit())
        .width(None)
        .build(k)
        .grow(1.0)
        .key("picker-hex");
    let top = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(new_cur)
        .child(dropper)
        .child(hex);
    let hsb = row()
        .w_full()
        .gap(6.0)
        .child(field(s, k, 0, "H", 360.0, "°"))
        .child(field(s, k, 1, "S", 100.0, "%"))
        .child(field(s, k, 2, "B", 100.0, "%"));
    let rgbf = row()
        .w_full()
        .gap(6.0)
        .child(field(s, k, 3, "R", 255.0, ""))
        .child(field(s, k, 4, "G", 255.0, ""))
        .child(field(s, k, 5, "B", 255.0, ""));
    let line = |label: &str, colors: Vec<El>| -> El {
        row()
            .w_full()
            .gap(6.0)
            .center_y()
            .child(view_kit::label(label.to_string()).w(52.0))
            .child(row().gap(5.0).center_y().wrap().children(colors).grow(1.0))
    };
    let presets = PRESETS
        .iter()
        .enumerate()
        .map(|(n, c_)| pick_swatch(format!("picker-preset-{n}"), *c_, *c_ == rgb))
        .collect();
    let mut body = col()
        .w_full()
        .gap(10.0)
        .padding(12.0)
        .child(row().w_full().gap(8.0).child(square).child(strip))
        .child(top)
        .child(hsb)
        .child(rgbf)
        .child(line("Presets", presets));
    let recent = &s.prefs.prefs.recent_colors;
    if !recent.is_empty() {
        body = body.child(line(
            "Recent",
            recent
                .iter()
                .enumerate()
                .map(|(n, c_)| pick_swatch(format!("picker-recent-{n}"), *c_, *c_ == rgb))
                .collect(),
        ));
    }
    let mut saved: Vec<El> = s
        .prefs
        .prefs
        .swatches
        .iter()
        .enumerate()
        .map(|(n, c_)| {
            let col_ = *c_;
            pick_swatch(format!("picker-saved-{n}"), col_, col_ == rgb)
                .help(format!("{} · right-click to remove", to_hex(col_)))
                .on_secondary_press(move |s: &mut State, _, _: &mut Tx| s.remove_swatch(col_))
        })
        .collect();
    saved.push(
        row()
            .key("picker-add-swatch")
            .role("button")
            .label("Add to swatches")
            .size(18.0, 18.0)
            .radius(4.0)
            .center()
            .border(1.0, c(0x4a505c))
            .cursor(Cursor::Pointer)
            .child(rune::icon(&icons::ADD, 12.0).color(muted()))
            .help("Add to swatches".to_string())
            .help_delay(QUICK_TIP)
            .on_press(|s: &mut State| s.add_swatch()),
    );
    body.child(line("Swatches", saved))
}

/// A color swatch that opens the picker for `target` (`size` points).
pub fn color_well(s: &State, k: &Kit, layer: &mut Vec<El>, target: ColorTarget, size: f32) -> El {
    let rgb = s.target_color(target);
    let trigger = sw(rgb, size)
        .key(format!("{}-open", well_key(target)))
        .role("button")
        .label(format!("{}: {}", target.name(), to_hex(rgb)))
        .focusable(true)
        .border(1.0, c(0x4a505c))
        .cursor(Cursor::Pointer)
        .help(format!("{} {}", target.name(), to_hex(rgb)))
        .help_delay(QUICK_TIP)
        .on_press(move |s: &mut State| s.toggle_picker(target));
    color_popover(s, k, layer, target, trigger)
}

fn well_key(target: ColorTarget) -> &'static str {
    match target {
        ColorTarget::TextFill => "well-text-fill",
        ColorTarget::TextStroke => "well-text-stroke",
        ColorTarget::Knockout => "well-knockout",
        ColorTarget::Garment => "well-garment",
        ColorTarget::Proof => "well-proof",
        ColorTarget::ReplaceTo => "well-replace-to",
    }
}

/// The picker for `target` as a popover on `trigger` (which opens it with
/// [`State::toggle_picker`]).
pub fn color_popover(
    s: &State,
    k: &Kit,
    layer: &mut Vec<El>,
    target: ColorTarget,
    trigger: El,
) -> El {
    let open = s.picker.as_ref().filter(|p| p.target == target);
    let body = match open {
        Some(p) => picker_body(s, k, p),
        None => el(),
    };
    Popover::new(well_key(target))
        .trigger(trigger)
        .placement(Placement::BottomStart)
        .width(SQ_W + STRIP_W + 8.0 + 24.0)
        .child(body)
        .open(open.is_some())
        .on_close(|s: &mut State| {
            // The eyedropper's click on the artwork lands outside the
            // popover: keep it armed so that click can pick.
            if !matches!(s.tools.pick, Pick::Color(_)) {
                s.close_picker();
            }
        })
        .build(k, layer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hsv_rgb_round_trips() {
        for rgb in [
            [0, 0, 0],
            [255, 255, 255],
            [128, 128, 128],
            [255, 0, 0],
            [0, 255, 0],
            [0, 0, 255],
            [12, 200, 99],
            [250, 140, 3],
            [77, 13, 190],
        ] {
            let (h, s, v) = rgb_to_hsv(rgb, 0.0);
            assert_eq!(hsv_to_rgb(h, s, v), rgb, "{rgb:?}");
        }
        // Grays keep the hue they're given; 0/100 % ends.
        assert_eq!(rgb_to_hsv([90, 90, 90], 210.0).0, 210.0);
        assert_eq!(hsv_to_rgb(123.0, 0.0, 1.0), [255, 255, 255]);
        assert_eq!(hsv_to_rgb(300.0, 1.0, 0.0), [0, 0, 0]);
        assert_eq!(hsv_to_rgb(360.0, 1.0, 1.0), [255, 0, 0]);
        assert_eq!(hsv_to_rgb(-60.0, 1.0, 1.0), [255, 0, 255]);
    }

    #[test]
    fn hex_parses_and_prints() {
        assert_eq!(parse_hex("#FF8000"), Some([255, 128, 0]));
        assert_eq!(parse_hex("ff8000"), Some([255, 128, 0]));
        assert_eq!(parse_hex(" #f80 "), Some([255, 136, 0]));
        assert_eq!(parse_hex("abc"), Some([170, 187, 204]));
        assert_eq!(parse_hex("#12345"), None);
        assert_eq!(parse_hex("zzzzzz"), None);
        assert_eq!(parse_hex(""), None);
        assert_eq!(to_hex([255, 128, 0]), "#FF8000");
        assert_eq!(parse_hex(&to_hex([1, 2, 3])), Some([1, 2, 3]));
    }

    #[test]
    fn recent_colors_are_newest_first_without_duplicates() {
        let mut v = Vec::new();
        for i in 0..15u8 {
            push_front(&mut v, [i, 0, 0], RECENT_MAX);
        }
        assert_eq!(v.len(), RECENT_MAX);
        assert_eq!(v[0], [14, 0, 0]);
        push_front(&mut v, [10, 0, 0], RECENT_MAX);
        assert_eq!(v[0], [10, 0, 0]);
        assert_eq!(v.iter().filter(|c| **c == [10, 0, 0]).count(), 1);
        assert_eq!(v.len(), RECENT_MAX);
    }

    #[test]
    fn picker_edits_its_target_and_remembers_recent_colors() {
        let mut s = State::default();
        s.toggle_picker(ColorTarget::Garment);
        assert!(s.picker.is_some());
        s.picker_set_rgb([10, 20, 200]);
        assert_eq!(s.print.garment, Some([10, 20, 200]));
        assert_eq!(s.prefs.prefs.recent_colors[0], [10, 20, 200]);
        // Fields: hex and R commit through to the target.
        s.picker_hex = TextEdit::new("#00ff00");
        s.picker_hex_commit();
        assert_eq!(s.print.garment, Some([0, 255, 0]));
        s.picker_field(3, Some(255.0));
        assert_eq!(s.print.garment, Some([255, 255, 0]));
        s.picker_field(0, Some(240.0));
        assert_eq!(s.print.garment, Some([0, 0, 255]));
        // Square drags change brightness; the field values follow.
        s.picker_set_hsv(240.0, 1.0, 0.5, true);
        assert_eq!(s.print.garment, Some([0, 0, 128]));
        assert_eq!(s.picker_fields[2].value(), Some(50.0));
        // Swatches: added once, removed.
        s.add_swatch();
        s.add_swatch();
        assert_eq!(s.prefs.prefs.swatches, vec![[0, 0, 128]]);
        s.remove_swatch([0, 0, 128]);
        assert!(s.prefs.prefs.swatches.is_empty());
        // Toggling the same target closes it.
        s.toggle_picker(ColorTarget::Garment);
        assert!(s.picker.is_none());
    }

    #[test]
    fn eyedropper_sets_the_target_from_the_artwork() {
        let img = image::RgbaImage::from_pixel(10, 10, image::Rgba([30, 60, 90, 255]));
        let mut s = State::default();
        s.items.push(crate::Item::new("art", img, 10.0));
        s.toggle_picker(ColorTarget::Garment);
        s.toggle_picker_dropper();
        assert_eq!(s.tools.pick, Pick::Color(ColorTarget::Garment));
        s.picker_sample(0, 0.5, 0.5);
        assert_eq!(s.print.garment, Some([30, 60, 90]));
        assert_eq!(s.tools.pick, Pick::None);
        // Esc disarms without picking.
        s.toggle_picker_dropper();
        s.escape();
        assert_eq!(s.tools.pick, Pick::None);
    }
}
