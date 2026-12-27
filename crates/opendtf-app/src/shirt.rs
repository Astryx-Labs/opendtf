//! Shirt sizes: the largest print area for each shirt size (Settings › New
//! sheets › Shirt sizes), used by the options bar's Shirt size menu to fit a
//! design to a size, and by "One copy per size…" to add one copy of a design
//! per size of an order. The view is `view_shirt.rs`.
//!
//! A fit keeps the design's proportions and scales it (up or down) until it
//! touches the size's maximum width or height: `scale = min(maxW / w, maxH /
//! h)`. The design's top-left stays put, and the width is clamped to the
//! sheet the same way a typed W is.

use rune::TextEdit;
use rune_kit::NumberFieldState;
use serde::{Deserialize, Serialize};

use crate::State;

/// The largest size a shirt size may have, mm (60 in).
pub const MAX_MM: f32 = 60.0 * 25.4;

const IN: f32 = 25.4;

/// One shirt size: its name ("Adult L") and maximum print area, mm.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShirtSize {
    pub name: String,
    pub w_mm: f32,
    pub h_mm: f32,
}

/// A group of sizes (a tab in the menu, a card in Settings): Adult, Youth,
/// or one of the user's own (Toddler, Hoodie, Tote…).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShirtGroup {
    pub name: String,
    #[serde(default)]
    pub sizes: Vec<ShirtSize>,
}

/// Every group, in order. Missing from older preferences: the built-in sizes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShirtSizes {
    pub groups: Vec<ShirtGroup>,
}

fn size(name: &str, w_in: f32, h_in: f32) -> ShirtSize {
    ShirtSize {
        name: name.into(),
        w_mm: w_in * IN,
        h_mm: h_in * IN,
    }
}

impl Default for ShirtSizes {
    /// The common sizes, W × H in inches.
    fn default() -> Self {
        Self {
            groups: vec![
                ShirtGroup {
                    name: "Adult".into(),
                    sizes: vec![
                        size("Adult S", 10.0, 12.0),
                        size("Adult M", 10.0, 12.0),
                        size("Adult L", 10.5, 12.5),
                        size("Adult XL", 11.0, 13.0),
                        size("Adult 2X", 12.0, 14.0),
                        size("Adult 3X", 13.0, 15.0),
                        size("Adult 4X", 14.0, 16.0),
                    ],
                },
                ShirtGroup {
                    name: "Youth".into(),
                    sizes: vec![
                        size("Youth XS", 8.0, 12.0),
                        size("Youth S", 8.5, 12.0),
                        size("Youth M", 10.0, 12.5),
                        size("Youth L", 10.5, 12.0),
                        size("Youth XL", 11.0, 13.0),
                    ],
                },
            ],
        }
    }
}

impl ShirtSizes {
    pub fn get(&self, g: usize, s: usize) -> Option<&ShirtSize> {
        self.groups.get(g)?.sizes.get(s)
    }

    /// Every size, with its group and index, in order.
    pub fn all(&self) -> impl Iterator<Item = (usize, usize, &ShirtSize)> {
        self.groups
            .iter()
            .enumerate()
            .flat_map(|(g, gr)| gr.sizes.iter().enumerate().map(move |(s, z)| (g, s, z)))
    }

    /// The built-in size with this group and name (the default a changed
    /// value goes back to), if there is one.
    pub fn builtin(group: &str, name: &str) -> Option<ShirtSize> {
        ShirtSizes::default()
            .groups
            .into_iter()
            .find(|g| g.name == group)?
            .sizes
            .into_iter()
            .find(|s| s.name == name)
    }

    /// Sizes the same as their built-in value: `[w, h]` changed.
    pub fn changed(&self, g: usize, s: usize) -> [bool; 2] {
        let (Some(gr), Some(z)) = (self.groups.get(g), self.get(g, s)) else {
            return [false; 2];
        };
        match Self::builtin(&gr.name, &z.name) {
            Some(d) => [
                (d.w_mm - z.w_mm).abs() > 0.01,
                (d.h_mm - z.h_mm).abs() > 0.01,
            ],
            None => [false; 2],
        }
    }

    /// Anything differs from the built-in sizes.
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// The short label a size shows on its chip: the name without its group's
/// prefix ("Adult L" in Adult → "L"); a name that doesn't start with the
/// group's name shows in full. Derived, so renaming a size is the only edit
/// (there is no second label to keep in step).
pub fn short_label(group: &str, name: &str) -> String {
    let g = group.trim();
    let n = name.trim();
    if !g.is_empty()
        && n.len() > g.len()
        && n.is_char_boundary(g.len())
        && n[..g.len()].eq_ignore_ascii_case(g)
    {
        let rest = n[g.len()..].trim_start();
        if !rest.is_empty() && n[g.len()..].starts_with(char::is_whitespace) {
            return rest.to_string();
        }
    }
    n.to_string()
}

/// How much a `w` × `h` design scales to fit inside `max_w` × `max_h`
/// keeping its proportions (above 1 = it grows).
pub fn fit_scale(w: f32, h: f32, max_w: f32, max_h: f32) -> f32 {
    (max_w / w.max(1e-3)).min(max_h / h.max(1e-3))
}

/// A `w` × `h` design fitted inside `max_w` × `max_h` (proportions kept).
pub fn fitted(w: f32, h: f32, max_w: f32, max_h: f32) -> [f32; 2] {
    let k = fit_scale(w, h, max_w, max_h);
    [w * k, h * k]
}

/// The design's name for its copies: the file name without its extension,
/// and without a size a copy was already named after ("tiger · Adult L" →
/// "tiger").
pub fn design_name(name: &str, sizes: &ShirtSizes) -> String {
    let mut n = name.trim();
    if let Some((base, _)) = n.rsplit_once(" · ")
        && sizes
            .all()
            .any(|(_, _, z)| n.ends_with(&format!(" · {}", z.name)))
    {
        n = base;
    }
    if let Some((stem, ext)) = n.rsplit_once('.')
        && !stem.is_empty()
        && (1..=5).contains(&ext.len())
        && ext.chars().all(|c| c.is_ascii_alphanumeric())
    {
        n = stem;
    }
    n.to_string()
}

/// A length without trailing zeros: 10 → "10", 10.5 → "10.5", 10.25 → "10.25".
pub fn trim_num(v: f32, decimals: usize) -> String {
    let s = format!("{v:.decimals$}");
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        s
    }
}

/// The options bar's menu and the One copy per size dialog's state, and the
/// Settings page's fields.
pub struct ShirtUi {
    /// The menu's group tab.
    pub tab: usize,
    /// The size under the pointer (or keyboard focus) in the menu: the
    /// canvas previews it.
    pub hover: Option<(usize, usize)>,
    /// One copy per size… is open.
    pub order_open: bool,
    /// Its quantities, per group and size.
    pub order_qty: Vec<Vec<u32>>,
    /// Settings: each size's Max W and Max H (display units).
    pub fields: Vec<Vec<[NumberFieldState; 2]>>,
    /// Settings: each size's name.
    pub names: Vec<Vec<TextEdit>>,
    /// Settings: each group's name.
    pub group_names: Vec<TextEdit>,
    /// Settings: a refused value, shown under the cards.
    pub error: Option<String>,
    /// The last press on a Max W / Max H value (a second one soon after is
    /// a double-click: reset).
    pub last_press: Option<((usize, usize, usize), std::time::Instant)>,
    /// A field for an index that no longer exists (never shown).
    scratch: NumberFieldState,
    scratch_text: TextEdit,
}

impl Default for ShirtUi {
    fn default() -> Self {
        Self {
            tab: 0,
            hover: None,
            order_open: false,
            order_qty: Vec::new(),
            fields: Vec::new(),
            names: Vec::new(),
            group_names: Vec::new(),
            error: None,
            last_press: None,
            scratch: NumberFieldState::new(None),
            scratch_text: TextEdit::new(""),
        }
    }
}

impl ShirtUi {
    pub fn field(&mut self, g: usize, s: usize, j: usize) -> &mut NumberFieldState {
        match self.fields.get_mut(g).and_then(|r| r.get_mut(s)) {
            Some(f) => &mut f[j.min(1)],
            None => &mut self.scratch,
        }
    }
    pub fn name(&mut self, g: usize, s: usize) -> &mut TextEdit {
        match self.names.get_mut(g).and_then(|r| r.get_mut(s)) {
            Some(t) => t,
            None => &mut self.scratch_text,
        }
    }
    pub fn group_name(&mut self, g: usize) -> &mut TextEdit {
        match self.group_names.get_mut(g) {
            Some(t) => t,
            None => &mut self.scratch_text,
        }
    }
    pub fn qty(&self, g: usize, s: usize) -> u32 {
        self.order_qty
            .get(g)
            .and_then(|r| r.get(s))
            .copied()
            .unwrap_or(0)
    }
}

/// What the canvas shows while a size is hovered in the menu.
#[derive(Debug, Clone, PartialEq)]
pub struct Preview {
    /// The size's maximum box at each selected item's top-left, mm.
    pub boxes: Vec<[f32; 4]>,
    /// "Adult L · max 10.50 × 12.50 in → tiger becomes 8.73 × 12.50 in".
    pub label: String,
}

/// The menu key in [`State::open`].
pub const MENU: &str = "bar-shirt";

impl State {
    pub fn shirt_sizes(&self) -> &ShirtSizes {
        &self.prefs.prefs.shirt_sizes
    }

    /// "10.50 × 12.50 in" / "267 × 318 mm".
    pub fn fmt_pair(&self, w_mm: f32, h_mm: f32) -> String {
        if self.inch {
            format!("{:.2} × {:.2} in", w_mm / IN, h_mm / IN)
        } else {
            format!("{w_mm:.0} × {h_mm:.0} mm")
        }
    }

    /// A chip's "10.5 × 12.5" (inches) or "267 × 318" (mm).
    pub fn chip_dims(&self, z: &ShirtSize) -> String {
        let f = |mm: f32| {
            if self.inch {
                trim_num(mm / IN, 2)
            } else {
                trim_num(mm, 0)
            }
        };
        format!("{} × {}", f(z.w_mm), f(z.h_mm))
    }

    /// A chip's accessible label: "Adult L, up to 10.5 by 12.5 inches".
    pub fn chip_label(&self, z: &ShirtSize) -> String {
        let (w, h, unit) = if self.inch {
            (trim_num(z.w_mm / IN, 2), trim_num(z.h_mm / IN, 2), "inches")
        } else {
            (trim_num(z.w_mm, 0), trim_num(z.h_mm, 0), "millimeters")
        };
        format!("{}, up to {w} by {h} {unit}", z.name)
    }

    /// Item `i` fitted inside `z` with its top-left at `x` mm: the size the
    /// W edit would give it (clamped to the sheet), mm.
    fn shirt_fit_at(&self, i: usize, x: f32, z: &ShirtSize) -> Option<[f32; 2]> {
        let it = self.items.get(i)?;
        let (w, h) = (it.w_mm, it.h_mm());
        let [fw, _] = fitted(w, h, z.w_mm, z.h_mm);
        // As `set_width`: at least 5 mm, no wider than the sheet from `x`.
        let nw = fw.clamp(5.0, (self.roll_mm - x).max(5.0)).max(5.0);
        Some([nw, h * nw / w.max(1e-3)])
    }

    /// Item `i` fitted inside `z` where it is (its top-left kept).
    pub fn shirt_fit(&self, i: usize, z: &ShirtSize) -> Option<[f32; 2]> {
        let x = self.items.get(i)?.x_mm;
        self.shirt_fit_at(i, x, z)
    }

    /// The size a copy of item `i` gets for `z` (copies start at the left).
    pub fn shirt_copy_size(&self, i: usize, z: &ShirtSize) -> Option<[f32; 2]> {
        self.shirt_fit_at(i, 0.0, z)
    }

    /// Shirt size ▾ → a size: fit every selected item inside it, keeping
    /// each one's proportions and top-left (one undo step, as a W edit).
    pub fn apply_shirt_size(&mut self, g: usize, si: usize) {
        let Some(z) = self.shirt_sizes().get(g, si).cloned() else {
            return;
        };
        let sel: Vec<usize> = self
            .selection
            .iter()
            .copied()
            .filter(|&i| i < self.items.len())
            .collect();
        self.open = None;
        self.shirt.hover = None;
        if sel.is_empty() {
            return;
        }
        self.checkpoint_as("Shirt size");
        for &i in &sel {
            let Some([w, h]) = self.shirt_fit(i, &z) else {
                continue;
            };
            if !self.items[i].aspect_locked() {
                self.items[i].h_free = Some(h.max(2.0));
            }
            self.set_width_at(i, w, true);
        }
        self.sync_fields();
        let made = match (sel.len(), self.item()) {
            (1, Some(it)) => format!(
                "{} fits {}: {}",
                design_name(&it.name, self.shirt_sizes()),
                z.name,
                self.fmt_pair(it.w_mm, it.h_mm())
            ),
            (n, _) => format!(
                "{n} designs fit {} (max {})",
                z.name,
                self.fmt_pair(z.w_mm, z.h_mm)
            ),
        };
        // A design that grew into a neighbor: re-nest, as the size order
        // does (its own undo step), unless auto-nesting is off.
        if self.prefs.prefs.size_order_nest && self.boxes_touch(&sel) {
            self.message = Some(match self.nest_in_step() {
                crate::gang::NestStep::Done(m) => format!("{made}, re-nested: {m}"),
                crate::gang::NestStep::Started => {
                    format!("{made}. Re-nesting by shape… (its own undo step)")
                }
                crate::gang::NestStep::Skipped => format!("{made}."),
            });
        } else {
            self.message = Some(format!("{made}."));
        }
    }

    /// Whether any of `sel` now overlaps another item's box (closer than
    /// half the spacing).
    fn boxes_touch(&self, sel: &[usize]) -> bool {
        let pad = self.spacing_mm * 0.5;
        let r = |it: &crate::Item| [it.x_mm, it.y_mm, it.x_mm + it.w_mm, it.y_mm + it.h_mm()];
        sel.iter().any(|&i| {
            let a = r(&self.items[i]);
            self.items.iter().enumerate().any(|(j, b)| {
                let b = r(b);
                j != i
                    && a[0] < b[2] + pad
                    && b[0] < a[2] + pad
                    && a[1] < b[3] + pad
                    && b[1] < a[3] + pad
            })
        })
    }

    /// The canvas preview for the hovered size, while the menu is open.
    pub fn shirt_preview(&self) -> Option<Preview> {
        if self.open != Some(MENU) {
            return None;
        }
        let (g, si) = self.shirt.hover?;
        let z = self.shirt_sizes().get(g, si)?;
        let primary = self.primary()?;
        let boxes = self
            .selection
            .iter()
            .filter_map(|&i| self.items.get(i))
            .map(|it| [it.x_mm, it.y_mm, z.w_mm, z.h_mm])
            .collect();
        let it = &self.items[primary];
        let [w, h] = self.shirt_fit(primary, z)?;
        let mut label = format!(
            "{} · max {} → {} becomes {}",
            z.name,
            self.fmt_pair(z.w_mm, z.h_mm),
            design_name(&it.name, self.shirt_sizes()),
            self.fmt_pair(w, h)
        );
        let others = self.selection.len().saturating_sub(1);
        if others > 0 {
            label += &format!(" (+{others} more)");
        }
        Some(Preview { boxes, label })
    }

    /// Open or close the menu.
    pub fn toggle_shirt_menu(&mut self) {
        if self.open == Some(MENU) {
            self.close_shirt_menu();
        } else if self.has_selection() {
            self.open = Some(MENU);
            self.shirt.hover = None;
            let n = self.shirt_sizes().groups.len();
            self.shirt.tab = self.shirt.tab.min(n.saturating_sub(1));
        }
    }

    pub fn close_shirt_menu(&mut self) {
        if self.open == Some(MENU) {
            self.open = None;
        }
        self.shirt.hover = None;
    }

    /// One copy per size… needs one design: the dialog shows each copy's
    /// size, which depends on the design's proportions.
    pub fn can_order_sizes(&self) -> bool {
        self.has_selection() && !self.is_multi()
    }

    pub fn open_size_order(&mut self) {
        self.close_shirt_menu();
        if !self.can_order_sizes() {
            return;
        }
        self.shirt.order_qty = self
            .shirt_sizes()
            .groups
            .iter()
            .map(|g| vec![0; g.sizes.len()])
            .collect();
        self.shirt.order_open = true;
    }

    pub fn close_size_order(&mut self) {
        self.shirt.order_open = false;
    }

    /// A row's − / + (0 to 99).
    pub fn step_order_qty(&mut self, g: usize, si: usize, d: i32) {
        if let Some(q) = self.shirt.order_qty.get_mut(g).and_then(|r| r.get_mut(si)) {
            *q = (*q as i32 + d).clamp(0, 99) as u32;
        }
    }

    pub fn set_order_qty(&mut self, g: usize, si: usize, q: u32) {
        if let Some(v) = self.shirt.order_qty.get_mut(g).and_then(|r| r.get_mut(si)) {
            *v = q.min(99);
        }
    }

    /// (copies, sizes with at least one).
    pub fn order_totals(&self) -> (u32, usize) {
        let mut n = 0;
        let mut sizes = 0;
        for (g, si, _) in self.shirt_sizes().all() {
            let q = self.shirt.qty(g, si);
            n += q;
            sizes += (q > 0) as usize;
        }
        (n, sizes)
    }

    /// "Add N copies": one new item per copy, sized for its size and named
    /// "<design> · <size>", with the original's edits; packed below the
    /// sheet's items, then (if asked) the sheet is auto-nested. One undo
    /// step; a shape-aware nest runs on a worker and is a step of its own.
    pub fn add_size_copies(&mut self) {
        let Some(src) = self.primary().filter(|_| !self.is_multi()) else {
            return;
        };
        let wanted: Vec<(ShirtSize, u32)> = self
            .shirt_sizes()
            .all()
            .map(|(g, si, z)| (z.clone(), self.shirt.qty(g, si)))
            .filter(|(_, q)| *q > 0)
            .collect();
        if wanted.is_empty() {
            return;
        }
        let (total, kinds) = self.order_totals();
        let base = design_name(&self.items[src].name, self.shirt_sizes());
        self.checkpoint_as("One copy per size");
        let start = self.items.len();
        for (z, q) in &wanted {
            let Some([w, h]) = self.shirt_copy_size(src, z) else {
                continue;
            };
            for _ in 0..*q {
                let mut c = self.items[src].clone();
                c.name = format!("{base} · {}", z.name);
                c.x_mm = 0.0;
                c.w_mm = w;
                if c.h_free.is_some() {
                    c.h_free = Some(h.max(2.0));
                }
                self.items.push(c);
            }
        }
        // Packed upright below the sheet's items (a shirt design keeps its
        // orientation; Auto-nest below may still turn them if it's set to).
        let sizes: Vec<[f32; 2]> = self.items[start..]
            .iter()
            .map(|it| [it.w_mm, it.h_mm()])
            .collect();
        let top = self.items[..start]
            .iter()
            .map(|it| it.y_mm + it.h_mm())
            .fold(0.0, f32::max)
            + self.spacing_mm;
        let l = crate::gang::nest_boxes(
            &sizes,
            self.gang_width(),
            self.spacing_mm,
            crate::gang::Turns::None,
            crate::gang::Order::Best,
        );
        for (it, p) in self.items[start..].iter_mut().zip(&l.at) {
            it.x_mm = p.x;
            it.y_mm = top + p.y;
        }
        for i in start..self.items.len() {
            self.set_width_at(i, self.items[i].w_mm, true);
        }
        self.set_selection((start..self.items.len()).collect());
        self.shirt.order_open = false;
        let made = format!(
            "Added {total} {} of {base} in {kinds} {}",
            if total == 1 { "copy" } else { "copies" },
            if kinds == 1 { "size" } else { "sizes" }
        );
        if self.prefs.prefs.size_order_nest {
            match self.nest_in_step() {
                crate::gang::NestStep::Done(m) => {
                    self.message = Some(format!("{made}, auto-nested: {m}"));
                }
                crate::gang::NestStep::Started => {
                    self.message = Some(format!(
                        "{made}. Auto-nesting by shape… (its own undo step)"
                    ));
                }
                crate::gang::NestStep::Skipped => self.message = Some(format!("{made}.")),
            }
        } else {
            self.message = Some(format!("{made}."));
        }
    }

    pub fn toggle_order_nest(&mut self) {
        self.set_prefs(|p| p.size_order_nest = !p.size_order_nest);
    }

    // ── Settings › Media & layout › Shirt sizes ────────────────────────────────────────

    /// Refresh the page's fields from the preferences; `rebuild` also
    /// replaces the name fields (after a size or group was added, removed
    /// or reset). Field lists follow the groups' shape either way.
    pub fn sync_shirt_fields(&mut self, rebuild: bool) {
        let groups = self.prefs.prefs.shirt_sizes.groups.clone();
        let k = if self.inch { 1.0 / IN } else { 1.0 };
        let to_unit = move |mm: f32| Some(((mm * k * 100.0).round() / 100.0) as f64);
        let shape_ok = self.shirt.fields.len() == groups.len()
            && self
                .shirt
                .fields
                .iter()
                .zip(&groups)
                .all(|(f, g)| f.len() == g.sizes.len())
            && self.shirt.names.len() == groups.len()
            && self.shirt.group_names.len() == groups.len();
        if !shape_ok || rebuild {
            self.shirt.fields = groups
                .iter()
                .map(|g| {
                    g.sizes
                        .iter()
                        .map(|z| {
                            [
                                NumberFieldState::new(to_unit(z.w_mm)),
                                NumberFieldState::new(to_unit(z.h_mm)),
                            ]
                        })
                        .collect()
                })
                .collect();
            self.shirt.names = groups
                .iter()
                .map(|g| g.sizes.iter().map(|z| TextEdit::new(&z.name)).collect())
                .collect();
            self.shirt.group_names = groups.iter().map(|g| TextEdit::new(&g.name)).collect();
            return;
        }
        for (fs, g) in self.shirt.fields.iter_mut().zip(&groups) {
            for (f, z) in fs.iter_mut().zip(&g.sizes) {
                for (fj, mm) in f.iter_mut().zip([z.w_mm, z.h_mm]) {
                    if !fj.is_focused() && !fj.is_scrubbing() {
                        fj.set_value(to_unit(mm));
                    }
                }
            }
        }
    }

    /// Change the sizes and save them.
    fn set_shirts(&mut self, rebuild: bool, f: impl FnOnce(&mut ShirtSizes)) {
        let mut z = self.prefs.prefs.shirt_sizes.clone();
        f(&mut z);
        if z != self.prefs.prefs.shirt_sizes {
            self.set_prefs(|p| p.shirt_sizes = z);
        }
        self.sync_shirt_fields(rebuild);
    }

    /// A Max W (`j` 0) or Max H (1) was typed: positive and at most 60 in,
    /// else refused (shown under the cards; the size keeps its value).
    pub fn commit_shirt_value(&mut self, g: usize, si: usize, j: usize, v: Option<f64>) {
        let Some(v) = v.filter(|v| v.is_finite()) else {
            self.shirt.error = None;
            self.sync_shirt_fields(false);
            return;
        };
        let mm = self.from_unit(v as f32);
        if mm <= 0.0 || mm > MAX_MM + 0.01 {
            let name = self
                .shirt_sizes()
                .get(g, si)
                .map_or(String::new(), |z| z.name.clone());
            self.shirt.error = Some(format!(
                "{name}: a size must be more than 0 and at most {}. Keeping {}.",
                if self.inch { "60 in" } else { "1524 mm" },
                self.shirt_sizes()
                    .get(g, si)
                    .map_or(String::new(), |z| self.fmt_pair(z.w_mm, z.h_mm))
            ));
            self.shirt.field(g, si, j).set_value(Some(v));
            return;
        }
        self.shirt.error = None;
        self.set_shirts(false, |z| {
            if let Some(s) = z.groups.get_mut(g).and_then(|gr| gr.sizes.get_mut(si)) {
                if j == 0 {
                    s.w_mm = mm;
                } else {
                    s.h_mm = mm;
                }
            }
        });
        // The field shows what was saved (its own value can be the typed text).
        let shown = self
            .shirt_sizes()
            .get(g, si)
            .map(|z| if j == 0 { z.w_mm } else { z.h_mm });
        if let Some(mm) = shown {
            let v = ((self.to_unit(mm) * 100.0).round() / 100.0) as f64;
            self.shirt.field(g, si, j).set_value(Some(v));
        }
    }

    /// A press on a value: the second within the double-click time resets it.
    pub fn shirt_value_pressed(&mut self, g: usize, si: usize, j: usize) {
        let now = std::time::Instant::now();
        let at = (g, si, j);
        match self.shirt.last_press {
            Some((k, t)) if k == at && now.duration_since(t).as_millis() < 500 => {
                self.shirt.last_press = None;
                self.reset_shirt_value(g, si, j);
            }
            _ => self.shirt.last_press = Some((at, now)),
        }
    }

    /// Double-click a Max W / Max H: back to the built-in value (sizes that
    /// aren't built in have none).
    pub fn reset_shirt_value(&mut self, g: usize, si: usize, j: usize) {
        let d = {
            let z = self.shirt_sizes();
            let (Some(gr), Some(s)) = (z.groups.get(g), z.get(g, si)) else {
                return;
            };
            ShirtSizes::builtin(&gr.name, &s.name)
        };
        let Some(d) = d else { return };
        self.shirt.error = None;
        self.set_shirts(false, |z| {
            if let Some(s) = z.groups.get_mut(g).and_then(|gr| gr.sizes.get_mut(si)) {
                if j == 0 {
                    s.w_mm = d.w_mm;
                } else {
                    s.h_mm = d.h_mm;
                }
            }
        });
        let mm = if j == 0 { d.w_mm } else { d.h_mm };
        let v = ((self.to_unit(mm) * 100.0).round() / 100.0) as f64;
        self.shirt.field(g, si, j).set_value(Some(v));
    }

    /// A size's name was typed (live). An empty name is kept out of the
    /// preferences until it has text.
    pub fn shirt_name_changed(&mut self, g: usize, si: usize) {
        let t = self.shirt.name(g, si).text.trim().to_string();
        if t.is_empty() {
            self.shirt.error = Some("A size needs a name.".into());
            return;
        }
        self.shirt.error = None;
        self.set_shirts(false, |z| {
            if let Some(s) = z.groups.get_mut(g).and_then(|gr| gr.sizes.get_mut(si)) {
                s.name = t;
            }
        });
    }

    /// A group's name was typed (live): its sizes named after it follow
    /// ("Adult L" → "Hoodie L"), so their chips keep their short labels.
    pub fn shirt_group_renamed(&mut self, g: usize) {
        let t = self.shirt.group_name(g).text.trim().to_string();
        if t.is_empty() {
            self.shirt.error = Some("A group needs a name.".into());
            return;
        }
        self.shirt.error = None;
        let Some(old) = self.shirt_sizes().groups.get(g).map(|gr| gr.name.clone()) else {
            return;
        };
        if old == t {
            return;
        }
        self.set_prefs(|p| {
            if let Some(gr) = p.shirt_sizes.groups.get_mut(g) {
                gr.name = t.clone();
                for s in &mut gr.sizes {
                    if let Some(rest) = s.name.strip_prefix(&format!("{old} ")) {
                        s.name = format!("{t} {rest}");
                    }
                }
            }
        });
        // The sizes' name fields show the new names; the group's own field
        // (being typed in) stays as it is.
        let names: Vec<TextEdit> = self.shirt_sizes().groups[g]
            .sizes
            .iter()
            .map(|z| TextEdit::new(&z.name))
            .collect();
        if let Some(r) = self.shirt.names.get_mut(g) {
            *r = names;
        }
    }

    /// "+ Add size": a new size at the end of the group, as large as the
    /// group's last one (10 × 12 in in an empty group).
    pub fn add_shirt_size(&mut self, g: usize) {
        self.shirt.error = None;
        self.set_shirts(true, |z| {
            if let Some(gr) = z.groups.get_mut(g) {
                let (w, h) = gr
                    .sizes
                    .last()
                    .map_or((10.0 * IN, 12.0 * IN), |s| (s.w_mm, s.h_mm));
                let n = gr.sizes.len() + 1;
                let mut name = format!("{} size {n}", gr.name);
                let mut k = n;
                while gr.sizes.iter().any(|s| s.name == name) {
                    k += 1;
                    name = format!("{} size {k}", gr.name);
                }
                gr.sizes.push(ShirtSize {
                    name,
                    w_mm: w,
                    h_mm: h,
                });
            }
        });
    }

    pub fn remove_shirt_size(&mut self, g: usize, si: usize) {
        self.shirt.error = None;
        self.set_shirts(true, |z| {
            if let Some(gr) = z.groups.get_mut(g)
                && si < gr.sizes.len()
            {
                gr.sizes.remove(si);
            }
        });
    }

    /// "+ Add group": a new, empty group named "New group" (numbered if
    /// taken), to be named on the page.
    pub fn add_shirt_group(&mut self) {
        self.shirt.error = None;
        self.set_shirts(true, |z| {
            let mut name = "New group".to_string();
            let mut k = 1;
            while z.groups.iter().any(|g| g.name == name) {
                k += 1;
                name = format!("New group {k}");
            }
            z.groups.push(ShirtGroup {
                name,
                sizes: Vec::new(),
            });
        });
    }

    pub fn remove_shirt_group(&mut self, g: usize) {
        self.shirt.error = None;
        self.set_shirts(true, |z| {
            if g < z.groups.len() {
                z.groups.remove(g);
            }
        });
        let n = self.shirt_sizes().groups.len();
        self.shirt.tab = self.shirt.tab.min(n.saturating_sub(1));
    }

    /// "Reset to defaults": the built-in sizes and groups.
    pub fn reset_shirt_sizes(&mut self) {
        self.shirt.error = None;
        self.set_shirts(true, |z| *z = ShirtSizes::default());
        self.shirt.tab = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Item;
    use image::RgbaImage;

    const TOL: f32 = 0.02;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < TOL
    }

    /// A sheet with one `w_in` × `h_in` design at (x, y) mm, selected.
    fn one(w_in: f32, h_in: f32) -> State {
        let mut s = State {
            roll_mm: 600.0,
            ..State::default()
        };
        // 100 px per inch: the design's proportions are its pixels'.
        let img = RgbaImage::from_pixel(
            (w_in * 100.0) as u32,
            (h_in * 100.0) as u32,
            image::Rgba([200, 30, 30, 255]),
        );
        let mut it = Item::new("tiger.png", img, w_in * IN);
        it.x_mm = 10.0;
        it.y_mm = 20.0;
        s.items.push(it);
        s.select(Some(0));
        s
    }

    fn adult_l() -> ShirtSize {
        ShirtSizes::default().groups[0].sizes[2].clone()
    }

    #[test]
    fn a_tall_design_fits_the_height() {
        // The approved mock: 6 × 8.59 in in Adult L (10.5 × 12.5) → 8.73 × 12.50.
        let [w, h] = fitted(6.0, 8.59, 10.5, 12.5);
        assert!(close(w, 8.73) && close(h, 12.5), "{w} × {h}");
    }

    #[test]
    fn a_wide_design_fits_the_width() {
        let [w, h] = fitted(12.0, 4.0, 10.5, 12.5);
        assert!(close(w, 10.5) && close(h, 3.5), "{w} × {h}");
    }

    #[test]
    fn an_exact_fit_is_unchanged() {
        assert!((fit_scale(10.5, 12.5, 10.5, 12.5) - 1.0).abs() < 1e-6);
        let [w, h] = fitted(10.5, 12.5, 10.5, 12.5);
        assert!(close(w, 10.5) && close(h, 12.5));
    }

    #[test]
    fn small_designs_scale_up_and_large_ones_down() {
        assert!(fit_scale(2.0, 2.0, 10.0, 12.0) > 4.9);
        assert!(fit_scale(20.0, 30.0, 10.0, 12.0) < 0.5);
        let [w, h] = fitted(20.0, 30.0, 10.0, 12.0);
        assert!(close(w, 8.0) && close(h, 12.0), "{w} × {h}");
    }

    #[test]
    fn mm_units_fit_the_same_and_show_mm() {
        let mut s = one(6.0, 8.59);
        s.set_inch(false);
        let z = adult_l();
        let [w, h] = s.shirt_fit(0, &z).unwrap();
        assert!(
            (w - 8.73 * IN).abs() < 0.6 && (h - 12.5 * IN).abs() < 0.6,
            "{w} × {h}"
        );
        assert_eq!(s.chip_dims(&z), "267 × 318");
        assert_eq!(s.chip_label(&z), "Adult L, up to 267 by 318 millimeters");
        s.set_inch(true);
        assert_eq!(s.chip_dims(&z), "10.5 × 12.5");
        assert_eq!(s.chip_label(&z), "Adult L, up to 10.5 by 12.5 inches");
    }

    #[test]
    fn applying_a_size_keeps_the_top_left_and_proportions() {
        let mut s = one(6.0, 8.59);
        s.apply_shirt_size(0, 2);
        let it = &s.items[0];
        assert_eq!((it.x_mm, it.y_mm), (10.0, 20.0));
        assert!(close(it.w_mm / IN, 8.73), "{}", it.w_mm / IN);
        assert!(close(it.h_mm() / IN, 12.5), "{}", it.h_mm() / IN);
        assert_eq!(s.undo.len(), 1);
        assert_eq!(s.undo_title(), "Undo Shirt size");
        assert!(s.undo());
        assert!(close(s.items[0].w_mm / IN, 6.0));
    }

    #[test]
    fn a_size_wider_than_the_sheet_is_clamped_like_a_w_edit() {
        let mut s = one(6.0, 2.0);
        s.roll_mm = 200.0;
        s.items[0].x_mm = 50.0;
        // 14 × 16 in would make it 14 in wide: only 150 mm fits.
        s.apply_shirt_size(0, 6);
        let it = &s.items[0];
        assert!(close(it.w_mm, 150.0), "{}", it.w_mm);
        assert!(close(it.h_mm(), 50.0), "proportions kept: {}", it.h_mm());
    }

    #[test]
    fn an_unlocked_design_keeps_its_own_proportions() {
        let mut s = one(6.0, 6.0);
        s.items[0].h_free = Some(3.0 * IN);
        s.apply_shirt_size(0, 2);
        let it = &s.items[0];
        assert!(close(it.w_mm / IN, 10.5), "{}", it.w_mm / IN);
        assert!(close(it.h_mm() / IN, 5.25), "{}", it.h_mm() / IN);
    }

    #[test]
    fn a_design_that_grows_into_a_neighbor_is_re_nested() {
        let mut s = one(4.5, 7.35);
        s.gang.mode = crate::gang::Mode::Boxes;
        let img = RgbaImage::from_pixel(400, 400, image::Rgba([0, 0, 0, 255]));
        let mut next = Item::new("next.png", img, 4.0 * IN);
        next.x_mm = s.items[0].x_mm + 4.5 * IN + s.spacing_mm;
        next.y_mm = s.items[0].y_mm;
        s.items.push(next);
        s.set_selection(vec![0]);
        s.apply_shirt_size(0, 2);
        let t = s
            .items
            .iter()
            .position(|it| it.name == "tiger.png")
            .unwrap();
        // (Nesting may turn it; either way its long side is 12.5 in.)
        let long = s.items[t].h_mm().max(s.items[t].w_mm) / IN;
        assert!(close(long, 12.5), "{long}");
        assert!(!s.boxes_touch(&[0, 1]), "re-nested apart");
        assert!(
            s.message.as_deref().unwrap_or("").contains("re-nested"),
            "{:?}",
            s.message
        );

        // With auto-nest off it stays where it grew.
        let mut s = one(4.5, 7.35);
        s.prefs.prefs.size_order_nest = false;
        let img = RgbaImage::from_pixel(400, 400, image::Rgba([0, 0, 0, 255]));
        let mut next = Item::new("next.png", img, 4.0 * IN);
        next.x_mm = s.items[0].x_mm + 4.5 * IN + s.spacing_mm;
        next.y_mm = s.items[0].y_mm;
        s.items.push(next);
        s.set_selection(vec![0]);
        s.apply_shirt_size(0, 2);
        assert!(s.boxes_touch(&[0]));
    }

    #[test]
    fn several_selected_fit_each_one_as_one_undo_step() {
        let mut s = one(6.0, 8.59);
        let img = RgbaImage::from_pixel(1200, 400, image::Rgba([0, 0, 0, 255]));
        let mut wide = Item::new("banner.png", img, 12.0 * IN);
        wide.x_mm = 300.0;
        wide.y_mm = 5.0;
        s.items.push(wide);
        s.set_selection(vec![0, 1]);
        s.apply_shirt_size(0, 2);
        assert!(close(s.items[0].w_mm / IN, 8.73));
        assert!(close(s.items[0].h_mm() / IN, 12.5));
        assert!(close(s.items[1].w_mm / IN, 10.5));
        assert!(close(s.items[1].h_mm() / IN, 3.5));
        assert_eq!((s.items[1].x_mm, s.items[1].y_mm), (300.0, 5.0));
        assert_eq!(s.undo.len(), 1, "one step for both");
        assert!(s.undo());
        assert!(close(s.items[0].w_mm / IN, 6.0));
        assert!(close(s.items[1].w_mm / IN, 12.0));
        assert!(!s.can_undo());
    }

    #[test]
    fn the_hover_preview_boxes_the_size_at_each_anchor() {
        let mut s = one(6.0, 8.59);
        s.shirt.hover = Some((0, 2));
        assert!(s.shirt_preview().is_none(), "only while the menu is open");
        s.toggle_shirt_menu();
        s.shirt.hover = Some((0, 2));
        let p = s.shirt_preview().unwrap();
        assert_eq!(p.boxes.len(), 1);
        let b = p.boxes[0];
        assert_eq!((b[0], b[1]), (10.0, 20.0));
        assert!(close(b[2], 10.5 * IN) && close(b[3], 12.5 * IN), "{b:?}");
        assert_eq!(
            p.label,
            "Adult L · max 10.50 × 12.50 in → tiger becomes 8.73 × 12.50 in"
        );
        // Nothing changed yet.
        assert!(close(s.items[0].w_mm / IN, 6.0));
        assert!(!s.can_undo());
        s.close_shirt_menu();
        assert!(s.shirt_preview().is_none());
    }

    #[test]
    fn short_labels_drop_the_group_prefix() {
        assert_eq!(short_label("Adult", "Adult L"), "L");
        assert_eq!(short_label("Adult", "Adult 2X"), "2X");
        assert_eq!(short_label("Youth", "youth XS"), "XS");
        assert_eq!(short_label("Toddler", "2T"), "2T");
        assert_eq!(short_label("Adult", "Adulthood"), "Adulthood");
        assert_eq!(short_label("Adult", "Adult"), "Adult");
    }

    #[test]
    fn design_names_drop_the_extension_and_a_size() {
        let z = ShirtSizes::default();
        assert_eq!(design_name("tiger.png", &z), "tiger");
        assert_eq!(design_name("tiger · Adult L", &z), "tiger");
        assert_eq!(design_name("CREW 2026", &z), "CREW 2026");
        assert_eq!(design_name("v1.2 final", &z), "v1.2 final");
    }

    fn order(s: &mut State) {
        s.open_size_order();
        // The mock's order: Youth M 2, Adult M 3, Adult L 5, Adult XL 2, Adult 2X 2.
        s.set_order_qty(1, 2, 2);
        s.set_order_qty(0, 1, 3);
        s.set_order_qty(0, 2, 5);
        s.set_order_qty(0, 3, 2);
        s.set_order_qty(0, 4, 2);
    }

    #[test]
    fn one_copy_per_size_adds_named_sized_copies_as_one_step() {
        let mut s = one(6.0, 8.59);
        s.prefs.prefs.size_order_nest = false;
        order(&mut s);
        assert_eq!(s.order_totals(), (14, 5));
        s.add_size_copies();
        assert!(!s.shirt.order_open);
        assert_eq!(s.items.len(), 15);
        let named = |n: &str| s.items.iter().filter(|i| i.name == n).count();
        assert_eq!(named("tiger · Adult L"), 5);
        assert_eq!(named("tiger · Adult M"), 3);
        assert_eq!(named("tiger · Youth M"), 2);
        let l = s
            .items
            .iter()
            .find(|i| i.name == "tiger · Adult L")
            .unwrap();
        assert!(close(l.w_mm / IN, 8.73) && close(l.h_mm() / IN, 12.5));
        // Youth M (10 × 12.5) and Adult L (10.5 × 12.5): the same copy size
        // for a tall design, as the dialog notes.
        let m = s
            .items
            .iter()
            .find(|i| i.name == "tiger · Youth M")
            .unwrap();
        assert!(close(m.w_mm, l.w_mm));
        // Below the original, nothing overlapping it.
        let orig = &s.items[0];
        for it in &s.items[1..] {
            assert!(
                it.y_mm >= orig.y_mm + orig.h_mm() - 0.01,
                "{} at {}",
                it.name,
                it.y_mm
            );
        }
        assert_eq!(s.selection.len(), 14);
        assert_eq!(s.undo.len(), 1);
        assert_eq!(s.undo_title(), "Undo One copy per size");
        assert!(s.undo());
        assert_eq!(s.items.len(), 1);
        assert!(!s.can_undo());
    }

    #[test]
    fn one_copy_per_size_auto_nests_in_the_same_step() {
        let mut s = one(6.0, 8.59);
        assert!(s.prefs.prefs.size_order_nest, "on by default");
        assert_eq!(s.gang.mode, crate::gang::Mode::Boxes);
        order(&mut s);
        s.add_size_copies();
        assert_eq!(s.items.len(), 15);
        // Nested: the original moved to the top-left, the sheet packed.
        assert!(
            s.items
                .iter()
                .any(|i| i.x_mm.abs() < 0.01 && i.y_mm.abs() < 0.01)
        );
        assert!(s.message.as_deref().unwrap_or("").contains("auto-nested"));
        assert_eq!(s.undo.len(), 1, "add and nest are one step");
        assert!(s.undo());
        assert_eq!(s.items.len(), 1);
        assert_eq!((s.items[0].x_mm, s.items[0].y_mm), (10.0, 20.0));
    }

    #[test]
    fn one_copy_per_size_needs_exactly_one_design() {
        let mut s = one(6.0, 8.59);
        let img = RgbaImage::from_pixel(100, 100, image::Rgba([0, 0, 0, 255]));
        s.items.push(Item::new("b.png", img, 50.0));
        s.set_selection(vec![0, 1]);
        assert!(!s.can_order_sizes());
        s.open_size_order();
        assert!(!s.shirt.order_open);
        s.select(Some(0));
        s.open_size_order();
        assert!(s.shirt.order_open);
        // Nothing asked for: nothing added, no undo step.
        s.add_size_copies();
        assert_eq!(s.items.len(), 2);
        assert!(!s.can_undo());
    }

    #[test]
    fn settings_edit_add_remove_group_and_reset() {
        let mut s = State::default();
        s.sync_shirt_fields(true);
        // Edit Youth XL's width (inches).
        s.commit_shirt_value(1, 4, 0, Some(11.5));
        assert!(close(s.shirt_sizes().groups[1].sizes[4].w_mm, 11.5 * IN));
        assert_eq!(s.shirt_sizes().changed(1, 4), [true, false]);
        assert!(!s.shirt_sizes().is_default());
        // Double-click: back to 11.
        s.reset_shirt_value(1, 4, 0);
        assert_eq!(s.shirt_sizes().changed(1, 4), [false, false]);
        assert!(s.shirt_sizes().is_default());
        // Add and remove a size.
        s.add_shirt_size(0);
        assert_eq!(s.shirt_sizes().groups[0].sizes.len(), 8);
        assert_eq!(s.shirt_sizes().groups[0].sizes[7].name, "Adult size 8");
        assert_eq!(s.shirt.fields[0].len(), 8);
        s.remove_shirt_size(0, 7);
        assert_eq!(s.shirt_sizes().groups[0].sizes.len(), 7);
        // A group, named, with a size.
        s.add_shirt_group();
        assert_eq!(s.shirt_sizes().groups[2].name, "New group");
        *s.shirt.group_name(2) = TextEdit::new("Toddler");
        s.shirt_group_renamed(2);
        s.add_shirt_size(2);
        *s.shirt.name(2, 0) = TextEdit::new("Toddler 2T");
        s.shirt_name_changed(2, 0);
        let t = &s.shirt_sizes().groups[2];
        assert_eq!(
            (t.name.as_str(), t.sizes[0].name.as_str()),
            ("Toddler", "Toddler 2T")
        );
        assert_eq!(short_label(&t.name, &t.sizes[0].name), "2T");
        // Renaming the group renames its sizes.
        *s.shirt.group_name(2) = TextEdit::new("Kids");
        s.shirt_group_renamed(2);
        assert_eq!(s.shirt_sizes().groups[2].sizes[0].name, "Kids 2T");
        assert_eq!(s.shirt.names[2][0].text, "Kids 2T");
        s.remove_shirt_group(2);
        assert_eq!(s.shirt_sizes().groups.len(), 2);
        // Reset everything.
        s.commit_shirt_value(0, 0, 1, Some(13.0));
        s.remove_shirt_size(1, 0);
        s.reset_shirt_sizes();
        assert!(s.shirt_sizes().is_default());
        assert_eq!(s.shirt.fields[1].len(), 5);
    }

    #[test]
    fn settings_refuse_zero_and_over_60_inches() {
        let mut s = State::default();
        s.sync_shirt_fields(true);
        let before = s.shirt_sizes().clone();
        s.commit_shirt_value(0, 2, 0, Some(0.0));
        assert!(s.shirt.error.is_some());
        s.commit_shirt_value(0, 2, 1, Some(61.0));
        assert!(s.shirt.error.as_deref().unwrap().contains("60 in"));
        s.commit_shirt_value(0, 2, 1, Some(-3.0));
        assert_eq!(*s.shirt_sizes(), before, "nothing saved");
        s.commit_shirt_value(0, 2, 1, Some(60.0));
        assert!(s.shirt.error.is_none());
        assert!(close(s.shirt_sizes().groups[0].sizes[2].h_mm, MAX_MM));
        // mm: 1524 is the limit.
        s.set_inch(false);
        s.commit_shirt_value(0, 2, 0, Some(1525.0));
        assert!(s.shirt.error.as_deref().unwrap().contains("1524 mm"));
        s.commit_shirt_value(0, 2, 0, Some(300.0));
        assert!(close(s.shirt_sizes().groups[0].sizes[2].w_mm, 300.0));
        // An empty name isn't saved.
        *s.shirt.name(0, 2) = TextEdit::new("  ");
        s.shirt_name_changed(0, 2);
        assert_eq!(s.shirt_sizes().groups[0].sizes[2].name, "Adult L");
        assert!(s.shirt.error.is_some());
    }

    #[test]
    fn sizes_persist_and_old_prefs_get_the_defaults() {
        let dir = std::env::temp_dir().join(format!("opendtf-shirt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // Preferences from before 1.5: no shirt sizes, no order setting.
        std::fs::write(
            crate::prefs::Prefs::path(&dir),
            r#"{"version":1,"inch":true,"gap_mm":5.0}"#,
        )
        .unwrap();
        let p = crate::prefs::Prefs::load(&dir);
        assert_eq!(p.shirt_sizes, ShirtSizes::default());
        assert!(p.size_order_nest);
        // Edited sizes round-trip.
        let mut p = p;
        p.shirt_sizes.groups[0].sizes[0].w_mm = 9.0 * IN;
        p.shirt_sizes.groups.push(ShirtGroup {
            name: "Tote".into(),
            sizes: vec![size("Tote", 12.0, 12.0)],
        });
        p.size_order_nest = false;
        p.save(&dir).unwrap();
        let q = crate::prefs::Prefs::load(&dir);
        assert_eq!(q.shirt_sizes, p.shirt_sizes);
        assert!(!q.size_order_nest);
        // A group saved without sizes reads.
        std::fs::write(
            crate::prefs::Prefs::path(&dir),
            r#"{"version":1,"shirt_sizes":{"groups":[{"name":"Hoodie"}]}}"#,
        )
        .unwrap();
        let r = crate::prefs::Prefs::load(&dir);
        assert_eq!(r.shirt_sizes.groups.len(), 1);
        assert!(r.shirt_sizes.groups[0].sizes.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
