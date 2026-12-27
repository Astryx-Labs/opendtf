//! Settings › Costs & pricing: what the shop charges for its transfers (and for a
//! finished shirt on a customer proof), and the sheet's price in the cost
//! estimate.
//!
//! All money is integer: amounts in cents (hundredths of the currency the
//! cost settings use), rates in hundredths of a cent, areas in hundredths
//! of a square inch, film in hundredths of an inch. Rounding is always up,
//! to the step the user picked.
//!
//! A design's price, one transfer, by the mode:
//! * **Per sq in:** its printed bounds, W × H as the user sees them, × the
//!   rate.
//! * **Markup on cost:** its share of the sheet's ink and film cost (by
//!   area) × (1 + markup).
//! * **Per inch of film:** the sheet's film length × the rate is the price
//!   of the whole sheet, split across its transfers by area.
//!
//! Then, per design: the quantity discount for the copies of that design on
//! the sheet, the minimum, and rounding up. A customer proof's shirt price
//! is one transfer plus the blank and the pressing.

use serde::{Deserialize, Serialize};

use crate::State;

/// Hundredths of a cent per currency unit (rates are kept in these).
pub const RATE_PER_UNIT: i64 = 10_000;

/// How transfers are priced.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    PerSqIn,
    Markup,
    PerFilmInch,
}

impl Mode {
    pub const ALL: [Mode; 3] = [Mode::PerSqIn, Mode::Markup, Mode::PerFilmInch];
    pub fn name(self) -> &'static str {
        match self {
            Mode::PerSqIn => "Per sq in",
            Mode::Markup => "Markup on cost",
            Mode::PerFilmInch => "Per inch of film",
        }
    }
}

/// The rounding steps offered, cents.
pub const ROUND_STEPS: [i64; 3] = [5, 25, 100];

/// One quantity tier: from this many copies, this much off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tier {
    pub from: u32,
    pub off_pct: u32,
}

/// The user's selling prices (saved in the preferences).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Pricing {
    pub mode: Mode,
    /// Per square inch, hundredths of a cent ($0.06 = 600).
    pub per_sq_in: i64,
    /// Markup on the ink and film cost, percent (300 % = 4 × cost).
    pub markup_pct: u32,
    /// Per inch of film, hundredths of a cent ($0.50 = 5 000).
    pub per_film_in: i64,
    /// The least a transfer costs, cents.
    pub minimum: i64,
    /// Prices round up to a multiple of this, cents.
    pub round_to: i64,
    /// Quantity discounts by the copies of a design (the first from 1).
    pub tiers: [Tier; 3],
    /// Finished shirts (customer proofs): the blank, cents.
    pub blank: i64,
    /// … and pressing it, cents.
    pub pressing: i64,
    /// Show the sheet's price in the status bar.
    pub show_in_status: bool,
    /// The Pricing page has been opened (the first visit turns the status
    /// bar price on; after that the switch decides).
    pub seen: bool,
}

impl Default for Pricing {
    fn default() -> Self {
        Self {
            mode: Mode::PerSqIn,
            per_sq_in: 600,
            markup_pct: 300,
            per_film_in: 5_000,
            minimum: 300,
            round_to: 25,
            tiers: [
                Tier {
                    from: 1,
                    off_pct: 0,
                },
                Tier {
                    from: 12,
                    off_pct: 10,
                },
                Tier {
                    from: 50,
                    off_pct: 20,
                },
            ],
            blank: 600,
            pressing: 275,
            show_in_status: false,
            seen: false,
        }
    }
}

/// `v / d`, rounded up (both positive).
fn ceil_div(v: i128, d: i128) -> i128 {
    if d <= 0 {
        return v;
    }
    (v + d - 1).div_euclid(d)
}

impl Pricing {
    /// The tier for `copies` (the highest whose start it reaches).
    pub fn tier(&self, copies: u32) -> Tier {
        let mut t = self.tiers[0];
        for x in &self.tiers[1..] {
            if copies >= x.from && x.from > t.from {
                t = *x;
            }
        }
        Tier {
            from: t.from,
            off_pct: t.off_pct.min(100),
        }
    }

    fn step(&self) -> i64 {
        self.round_to.max(1)
    }

    /// One transfer from its raw price (millionths of the currency unit):
    /// the tier's discount, the minimum, then rounded up. Also whether the
    /// minimum set it.
    pub fn finish(&self, raw_e6: i128, copies: u32) -> (i64, bool) {
        let off = self.tier(copies).off_pct as i128;
        let discounted = ceil_div(raw_e6.max(0) * (100 - off), 100);
        let min_e6 = self.minimum.max(0) as i128 * 10_000;
        let at_min = discounted < min_e6;
        let v = discounted.max(min_e6);
        let step = self.step() as i128 * 10_000;
        ((ceil_div(v, step) * self.step() as i128) as i64, at_min)
    }

    /// Raw price of one transfer by area (per sq in), millionths.
    pub fn raw_area(&self, area_csqin: i64) -> i128 {
        area_csqin.max(0) as i128 * self.per_sq_in.max(0) as i128
    }

    /// A finished shirt: one transfer, the blank and the pressing, cents.
    pub fn shirt(&self, transfer: i64) -> i64 {
        transfer + self.blank.max(0) + self.pressing.max(0)
    }
}

/// W × H in mm as hundredths of a square inch.
pub fn area_csqin(w_mm: f32, h_mm: f32) -> i64 {
    let w = (w_mm as f64 / 25.4 * 100.0).round() as i64;
    let h = (h_mm as f64 / 25.4 * 100.0).round() as i64;
    // Hundredths of an inch each: their product is in 1/10 000 sq in.
    (w * h + 50) / 100
}

/// "$3.25" from cents (negative: "−$1.20").
pub fn money(cur: &str, cents: i64) -> String {
    let sign = if cents < 0 { "−" } else { "" };
    let c = cents.unsigned_abs();
    format!("{sign}{cur}{}.{:02}", crate::thousands(c / 100), c % 100)
}

/// A rate in hundredths of a cent: "$0.06", or "$0.065" when it needs it.
pub fn rate(cur: &str, e4: i64) -> String {
    let e4 = e4.max(0);
    if e4 % 100 == 0 {
        money(cur, e4 / 100)
    } else if e4 % 10 == 0 {
        format!("{cur}{}.{:03}", e4 / 10_000, (e4 % 10_000) / 10)
    } else {
        format!("{cur}{}.{:04}", e4 / 10_000, e4 % 10_000)
    }
}

/// One design on the sheet (its copies together).
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub name: String,
    pub w_mm: f32,
    pub h_mm: f32,
    pub copies: u32,
    /// One transfer, cents.
    pub each: i64,
    /// The minimum set the price.
    pub at_min: bool,
    /// The tier's discount, percent.
    pub off_pct: u32,
}

impl Line {
    pub fn total(&self) -> i64 {
        self.each * self.copies as i64
    }
}

/// What the sheet sells for.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Quote {
    pub lines: Vec<Line>,
    /// Ink and film, cents (rounded to the nearest cent).
    pub cost: i64,
    pub transfers: u32,
}

impl Quote {
    pub fn total(&self) -> i64 {
        self.lines.iter().map(Line::total).sum()
    }
    pub fn profit(&self) -> i64 {
        self.total() - self.cost
    }
}

/// A design as pricing sees it: name, printed size, copies.
#[derive(Debug, Clone, PartialEq)]
pub struct Design {
    pub name: String,
    pub w_mm: f32,
    pub h_mm: f32,
    pub copies: u32,
}

/// Price `designs` (copies grouped) on a sheet whose ink and film cost
/// `cost` (currency units) and whose film is `film_mm` long.
pub fn quote(p: &Pricing, designs: &[Design], cost: f64, film_mm: f32) -> Quote {
    let areas: Vec<i64> = designs
        .iter()
        .map(|d| area_csqin(d.w_mm, d.h_mm).max(1))
        .collect();
    let total_area: i128 = designs
        .iter()
        .zip(&areas)
        .map(|(d, a)| *a as i128 * d.copies as i128)
        .sum();
    let cost_e6 = (cost.max(0.0) * 1e6).round() as i128;
    let film_cin = (film_mm.max(0.0) as f64 / 25.4 * 100.0).round() as i128;
    let lines = designs
        .iter()
        .zip(&areas)
        .map(|(d, &a)| {
            let raw = match p.mode {
                Mode::PerSqIn => p.raw_area(a),
                Mode::Markup if total_area > 0 => {
                    cost_e6 * a as i128 * (100 + p.markup_pct as i128) / (100 * total_area)
                }
                // Hundredths of an inch × hundredths of a cent: millionths.
                Mode::PerFilmInch if total_area > 0 => {
                    film_cin * p.per_film_in.max(0) as i128 * a as i128 / total_area
                }
                _ => 0,
            };
            let (each, at_min) = p.finish(raw, d.copies);
            Line {
                name: d.name.clone(),
                w_mm: d.w_mm,
                h_mm: d.h_mm,
                copies: d.copies,
                each,
                at_min,
                off_pct: p.tier(d.copies).off_pct,
            }
        })
        .collect();
    Quote {
        lines,
        cost: (cost.max(0.0) * 100.0).round() as i64,
        transfers: designs.iter().map(|d| d.copies).sum(),
    }
}

/// A date as "December 22, 2026".
pub fn long_date(ms: i64) -> String {
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let t = rune::LocalTime::at(ms);
    format!(
        "{} {}, {}",
        MONTHS[(t.month as usize).clamp(1, 12) - 1],
        t.day,
        t.year
    )
}

/// The money fields among [`Fields`] and their most decimals (rates can
/// go to a hundredth of a cent).
pub fn money_decimals(i: usize) -> Option<u8> {
    match i {
        0 | 2 => Some(4),
        3..=5 => Some(2),
        _ => None,
    }
}

/// Settings › Costs & pricing's number fields: 0 per sq in, 1 markup %, 2 per inch
/// of film, 3 minimum, 4 blank, 5 pressing, 6 and 7 where tiers 2 and 3
/// start, 8–10 the tiers' discounts.
#[derive(Default)]
pub struct Fields(pub [rune_kit::NumberFieldState; 11]);

impl Pricing {
    /// The fields' values (currency units, percent, copies).
    pub fn field_values(&self) -> [f64; 11] {
        let u = |c: i64| c as f64 / 100.0;
        let r = |e4: i64| e4 as f64 / RATE_PER_UNIT as f64;
        [
            r(self.per_sq_in),
            self.markup_pct as f64,
            r(self.per_film_in),
            u(self.minimum),
            u(self.blank),
            u(self.pressing),
            self.tiers[1].from as f64,
            self.tiers[2].from as f64,
            self.tiers[0].off_pct as f64,
            self.tiers[1].off_pct as f64,
            self.tiers[2].off_pct as f64,
        ]
    }

    /// Field `i` committed with `v` (out of range values are clamped; tier
    /// starts stay in order).
    pub fn set_field(&mut self, i: usize, v: f64) {
        if !v.is_finite() {
            return;
        }
        let v = v.max(0.0);
        let cents = (v * 100.0).round() as i64;
        let e4 = (v * RATE_PER_UNIT as f64).round() as i64;
        match i {
            0 => self.per_sq_in = e4,
            1 => self.markup_pct = v.round().min(10_000.0) as u32,
            2 => self.per_film_in = e4,
            3 => self.minimum = cents,
            4 => self.blank = cents,
            5 => self.pressing = cents,
            6 => {
                self.tiers[1].from = (v.round() as u32).max(2);
                self.tiers[2].from = self.tiers[2].from.max(self.tiers[1].from + 1);
            }
            7 => self.tiers[2].from = (v.round() as u32).max(self.tiers[1].from + 1),
            8..=10 => self.tiers[i - 8].off_pct = v.round().min(100.0) as u32,
            _ => {}
        }
    }
}

impl State {
    pub fn pricing(&self) -> &Pricing {
        &self.prefs.prefs.pricing
    }

    /// Show the prices in the fields (unless one is being typed in): money
    /// as "$3.00".
    pub fn sync_pricing_fields(&mut self) {
        let vals = self.prefs.prefs.pricing.field_values();
        let cur = self.prices.currency.clone();
        for (i, (f, v)) in self.pricing_fields.0.iter_mut().zip(vals).enumerate() {
            match money_decimals(i) {
                Some(d) => crate::view_kit::set_money(f, &cur, v, d),
                None if !f.is_focused() => f.set_value(Some(v)),
                None => {}
            }
        }
    }

    /// A Pricing field was committed.
    pub fn commit_pricing(&mut self, i: usize, v: Option<f64>) {
        if let Some(v) = v {
            self.set_pricing(|p| p.set_field(i, v));
        }
        self.sync_pricing_fields();
    }

    /// Settings › Costs & pricing opened: the first visit turns the status bar's
    /// price on (the switch on the page turns it off again).
    pub fn pricing_seen(&mut self) {
        if !self.pricing().seen {
            self.set_pricing(|p| {
                p.seen = true;
                p.show_in_status = true;
            });
        }
        self.sync_pricing_fields();
    }

    /// Change the prices (saved).
    pub fn set_pricing(&mut self, f: impl FnOnce(&mut Pricing)) {
        let mut p = self.prefs.prefs.pricing.clone();
        f(&mut p);
        if p != self.prefs.prefs.pricing {
            self.set_prefs(|q| q.pricing = p);
        }
        self.sync_pricing_fields();
    }

    /// The sheet's designs with their copies together (same name and size).
    pub fn price_designs(&self) -> Vec<Design> {
        let mut out: Vec<Design> = Vec::new();
        for it in &self.items {
            let (w, h) = (it.w_mm, it.h_mm());
            match out.iter_mut().find(|d| {
                d.name == it.name && (d.w_mm - w).abs() < 0.05 && (d.h_mm - h).abs() < 0.05
            }) {
                Some(d) => d.copies += 1,
                None => out.push(Design {
                    name: it.name.clone(),
                    w_mm: w,
                    h_mm: h,
                    copies: 1,
                }),
            }
        }
        out
    }

    /// The sheet's quote from the prices and the cost estimate.
    pub fn sheet_quote(&self) -> Quote {
        let e = self.sheet_estimate();
        quote(
            self.pricing(),
            &self.price_designs(),
            e.cost(&self.prices).total,
            self.length_mm(),
        )
    }

    /// Money in the cost settings' currency.
    pub fn money(&self, cents: i64) -> String {
        money(&self.prices.currency, cents)
    }

    /// The status bar shows the sheet's price.
    pub fn shows_prices(&self) -> bool {
        self.pricing().show_in_status
    }

    /// One transfer of item `i` as the sheet prices it, cents (with the
    /// copies of it on the sheet).
    pub fn item_price(&self, i: usize) -> Option<i64> {
        let it = self.items.get(i)?;
        let q = self.sheet_quote();
        q.lines
            .iter()
            .find(|l| {
                l.name == it.name
                    && (l.w_mm - it.w_mm).abs() < 0.05
                    && (l.h_mm - it.h_mm()).abs() < 0.05
            })
            .map(|l| l.each)
    }

    /// The worked example under the Pricing fields, for the selected design
    /// (or a 6.00 × 8.59 in sample).
    pub fn pricing_example(&self) -> String {
        let p = self.pricing();
        let cur = &self.prices.currency;
        let (name, w, h, copies) = match self.item() {
            Some(it) => {
                let copies = self
                    .price_designs()
                    .into_iter()
                    .find(|d| d.name == it.name && (d.w_mm - it.w_mm).abs() < 0.05)
                    .map_or(1, |d| d.copies);
                (it.name.clone(), it.w_mm, it.h_mm(), copies)
            }
            None => ("A design".to_string(), 6.0 * 25.4, 8.59 * 25.4, 1),
        };
        let stem = name
            .rsplit_once('.')
            .map_or(name.as_str(), |(s, _)| s)
            .to_string();
        let a = area_csqin(w, h);
        let size = format!("{:.2} × {:.2} in", w / 25.4, h / 25.4);
        let (each, at_min, raw_line) = match p.mode {
            Mode::PerSqIn => {
                let raw = p.raw_area(a);
                let (each, m) = p.finish(raw, copies);
                (
                    each,
                    m,
                    format!(
                        "{stem} at {size} = {}.{:01} sq in × {} = {}",
                        a / 100,
                        (a % 100) / 10,
                        rate(cur, p.per_sq_in),
                        money(cur, ((raw + 5_000) / 10_000) as i64)
                    ),
                )
            }
            Mode::Markup | Mode::PerFilmInch => {
                let q = self.sheet_quote();
                let line = q
                    .lines
                    .iter()
                    .find(|l| l.name == name && (l.w_mm - w).abs() < 0.05);
                match line {
                    Some(l) => (
                        l.each,
                        l.at_min,
                        if p.mode == Mode::Markup {
                            format!(
                                "{stem} at {size}: its share of the sheet's {} ink and film, plus {} %",
                                money(cur, q.cost),
                                p.markup_pct
                            )
                        } else {
                            format!(
                                "{stem} at {size}: its share by area of {} of film × {}",
                                self.fmt_len(self.length_mm()),
                                rate(cur, p.per_film_in)
                            )
                        },
                    ),
                    None => {
                        let (each, m) = p.finish(0, 1);
                        (
                            each,
                            m,
                            "Add designs to the sheet to see their share".to_string(),
                        )
                    }
                }
            }
        };
        let mut t = raw_line;
        let off = p.tier(copies).off_pct;
        if off > 0 {
            t += &format!(", {off} % off for {copies} copies");
        }
        t += &if at_min {
            format!(", the {} minimum.", money(cur, p.minimum))
        } else {
            format!(", rounded up to {}.", money(cur, each))
        };
        t += &format!(
            " On a shirt: {} + {} + {} = {}",
            money(cur, each),
            money(cur, p.blank),
            money(cur, p.pressing),
            money(cur, p.shirt(each))
        );
        t
    }

    /// Copy quote: a plain-text quote for the sheet.
    pub fn quote_text(&self, now_ms: i64) -> String {
        let q = self.sheet_quote();
        let shop = self.prefs.prefs.proof.shop.trim().to_string();
        let mut t = String::new();
        if !shop.is_empty() {
            t += &format!("{shop}\n");
        }
        t += &format!("Quote · {}\n\n", long_date(now_ms));
        for l in &q.lines {
            t += &format!(
                "{} · {} · {} × {}{} = {}\n",
                l.name,
                self.fmt_size(l.w_mm, l.h_mm),
                l.copies,
                self.money(l.each),
                if l.at_min { " (minimum)" } else { "" },
                self.money(l.total())
            );
        }
        t += &format!(
            "\nTotal, {} transfer{}: {}\n",
            q.transfers,
            if q.transfers == 1 { "" } else { "s" },
            self.money(q.total())
        );
        t
    }
}

// ── headless scenes ──────────────────────────────────────────────────

fn scene_order(s: &mut State) {
    if !crate::scenes::order_sheet(s, true) {
        crate::scenes::scene_sheet_pub(s);
    }
    crate::scenes::render_all_now(s);
    s.prefs.prefs.proof.shop = "Sample Shop".into();
    if let Some(i) = s.items.iter().position(|it| it.name.contains("tiger")) {
        s.select(Some(i));
    }
    s.message = None;
}

/// Settings › Costs & pricing with the tiger selected (the worked example).
pub fn scene_settings(s: &mut State) {
    scene_order(s);
    s.open_prefs();
    s.prefs_open_page(crate::prefs::Page::Pricing);
}

/// The status bar's estimate with prices: the order sheet's quote.
pub fn scene_popover(s: &mut State) {
    scene_order(s);
    s.set_pricing(|p| {
        p.seen = true;
        p.show_in_status = true;
    });
    s.cost_open = true;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(name: &str, w_in: f32, h_in: f32, copies: u32) -> Design {
        Design {
            name: name.into(),
            w_mm: w_in * 25.4,
            h_mm: h_in * 25.4,
            copies,
        }
    }

    #[test]
    fn per_square_inch_rounds_up_to_the_step() {
        let p = Pricing::default();
        // 6.00 × 8.59 = 51.54 sq in × $0.06 = $3.0924 → $3.25.
        assert_eq!(area_csqin(6.0 * 25.4, 8.59 * 25.4), 5154);
        let q = quote(&p, &[d("tiger.png", 6.0, 8.59, 1)], 1.0, 300.0);
        assert_eq!(q.lines[0].each, 325);
        assert!(!q.lines[0].at_min);
        // A step of 5 ¢: $3.10; of $1: $4.00.
        let p5 = Pricing {
            round_to: 5,
            ..p.clone()
        };
        assert_eq!(
            quote(&p5, &[d("t", 6.0, 8.59, 1)], 1.0, 0.0).lines[0].each,
            310
        );
        let p100 = Pricing {
            round_to: 100,
            ..p.clone()
        };
        assert_eq!(
            quote(&p100, &[d("t", 6.0, 8.59, 1)], 1.0, 0.0).lines[0].each,
            400
        );
        // Exactly on a step stays: 50 sq in × $0.06 = $3.00 → $3.00.
        assert_eq!(
            quote(&p5, &[d("t", 5.0, 10.0, 1)], 1.0, 0.0).lines[0].each,
            300
        );
        assert_eq!(money("$", 325), "$3.25");
        assert_eq!(money("€", 123_456), "€1,234.56");
        assert_eq!(money("$", -120), "−$1.20");
        assert_eq!(rate("$", 600), "$0.06");
        assert_eq!(rate("$", 650), "$0.065");
        assert_eq!(rate("$", 5_000), "$0.50");
    }

    #[test]
    fn the_minimum_sets_small_transfers() {
        let p = Pricing::default();
        // 3 × 3 in = 9 sq in × $0.06 = $0.54: the $3.00 minimum.
        let q = quote(&p, &[d("pocket", 3.0, 3.0, 2)], 1.0, 0.0);
        assert_eq!(q.lines[0].each, 300);
        assert!(q.lines[0].at_min);
        assert_eq!(q.lines[0].total(), 600);
        // A minimum off the step rounds up too ($2.90 → $3.00).
        let p = Pricing { minimum: 290, ..p };
        let q = quote(&p, &[d("pocket", 3.0, 3.0, 1)], 1.0, 0.0);
        assert_eq!(q.lines[0].each, 300);
    }

    #[test]
    fn quantity_tiers_go_by_the_copies_of_a_design() {
        let p = Pricing {
            minimum: 0,
            round_to: 5,
            ..Pricing::default()
        };
        // 10 × 10 in = 100 sq in × $0.06 = $6.00 each.
        let each = |n| quote(&p, &[d("logo", 10.0, 10.0, n)], 1.0, 0.0).lines[0].each;
        assert_eq!(each(1), 600);
        assert_eq!(each(11), 600);
        assert_eq!(each(12), 540, "10 % off from 12");
        assert_eq!(each(49), 540);
        assert_eq!(each(50), 480, "20 % off from 50");
        assert_eq!(p.tier(200).off_pct, 20);
        // Each design has its own copies.
        let q = quote(
            &p,
            &[d("a", 10.0, 10.0, 12), d("b", 10.0, 10.0, 1)],
            1.0,
            0.0,
        );
        assert_eq!((q.lines[0].each, q.lines[1].each), (540, 600));
        assert_eq!(q.total(), 12 * 540 + 600);
        assert_eq!(q.transfers, 13);
        // Discounts below the minimum stop at it.
        let p = Pricing { minimum: 590, ..p };
        let q = quote(&p, &[d("logo", 10.0, 10.0, 12)], 1.0, 0.0);
        assert_eq!(q.lines[0].each, 590);
        assert!(q.lines[0].at_min);
    }

    #[test]
    fn markup_splits_the_sheet_cost_by_area() {
        let p = Pricing {
            mode: Mode::Markup,
            minimum: 0,
            round_to: 5,
            ..Pricing::default()
        };
        // $2.00 of ink and film; 300 % markup = $8.00 for the sheet. One
        // design has 3/4 of the area (3 copies of 1 sq in + one of 1 sq in).
        let q = quote(&p, &[d("a", 1.0, 1.0, 3), d("b", 1.0, 1.0, 1)], 2.0, 0.0);
        assert_eq!(q.lines[0].each, 200);
        assert_eq!(q.lines[1].each, 200);
        assert_eq!(q.total(), 800);
        assert_eq!(q.cost, 200);
        assert_eq!(q.profit(), 600);
    }

    #[test]
    fn per_inch_of_film_prices_the_sheet_and_splits_it_by_area() {
        let p = Pricing {
            mode: Mode::PerFilmInch,
            minimum: 0,
            round_to: 5,
            ..Pricing::default()
        };
        // 40 in of film × $0.50 = $20.00 for the sheet: 3 : 1 by area.
        let q = quote(
            &p,
            &[d("big", 6.0, 6.0, 1), d("small", 3.0, 4.0, 1)],
            1.0,
            40.0 * 25.4,
        );
        assert_eq!(q.lines[0].each, 1500);
        assert_eq!(q.lines[1].each, 500);
        assert_eq!(q.total(), 2000);
    }

    #[test]
    fn no_designs_cost_nothing() {
        for mode in Mode::ALL {
            let p = Pricing {
                mode,
                ..Pricing::default()
            };
            let q = quote(&p, &[], 0.0, 0.0);
            assert!(q.lines.is_empty());
            assert_eq!((q.total(), q.cost, q.transfers, q.profit()), (0, 0, 0, 0));
        }
        let s = State::default();
        assert_eq!(s.sheet_quote().total(), 0);
    }

    /// Money fields read "$3.00", "$0.06", "$0.50", "$6.00", "$2.75"; typing
    /// "3" into the minimum stores 300 cents.
    #[test]
    fn money_fields_show_cents() {
        let mut s = State::default();
        s.sync_pricing_fields();
        let t = |s: &State, i: usize| s.pricing_fields.0[i].text().to_string();
        assert_eq!(
            [t(&s, 0), t(&s, 2), t(&s, 3), t(&s, 4), t(&s, 5)],
            ["$0.06", "$0.50", "$3.00", "$6.00", "$2.75"]
        );
        assert_eq!(t(&s, 1), "300");
        s.commit_pricing(3, crate::view_kit::money_parse("$", "3.5"));
        assert_eq!(s.pricing().minimum, 350);
        assert_eq!(t(&s, 3), "$3.50");
        s.commit_pricing(0, crate::view_kit::money_parse("$", "$0.065"));
        assert_eq!(s.pricing().per_sq_in, 650);
        assert_eq!(t(&s, 0), "$0.065");
    }

    #[test]
    fn a_finished_shirt_adds_the_blank_and_pressing() {
        let p = Pricing::default();
        assert_eq!(p.shirt(325), 1200);
        let s = State::default();
        assert_eq!(
            s.pricing_example(),
            "A design at 6.00 × 8.59 in = 51.5 sq in × $0.06 = $3.09, rounded up to $3.25. \
             On a shirt: $3.25 + $6.00 + $2.75 = $12.00"
        );
    }

    #[test]
    fn old_preferences_get_the_default_prices_and_no_status_price() {
        let p: crate::prefs::Prefs = serde_json::from_str("{}").unwrap();
        assert_eq!(p.pricing, Pricing::default());
        assert!(
            !p.pricing.show_in_status,
            "no invented prices for existing users"
        );
        let mut s = State::default();
        s.set_pricing(|p| {
            p.mode = Mode::PerFilmInch;
            p.tiers[1].from = 10;
        });
        let json = serde_json::to_string(&s.prefs.prefs).unwrap();
        let back: crate::prefs::Prefs = serde_json::from_str(&json).unwrap();
        assert_eq!(back.pricing.mode, Mode::PerFilmInch);
        assert_eq!(back.pricing.tiers[1].from, 10);
    }

    #[test]
    fn the_sheet_quote_groups_copies_and_copies_as_text() {
        let mut s = State::default();
        let img = image::RgbaImage::from_pixel(60, 86, image::Rgba([200, 30, 30, 255]));
        s.items
            .push(crate::Item::new("tiger.png", img.clone(), 6.0 * 25.4));
        s.items
            .push(crate::Item::new("pocket.png", img, 3.0 * 25.4));
        let c = s.items[1].clone();
        s.items.push(c);
        let q = s.sheet_quote();
        assert_eq!(q.lines.len(), 2);
        assert_eq!((q.lines[1].copies, q.lines[1].each), (2, 300));
        assert_eq!(q.transfers, 3);
        s.prefs.prefs.proof.shop = "Sample Shop".into();
        let t = s.quote_text(0);
        assert!(t.starts_with("Sample Shop\nQuote · "), "{t}");
        assert!(
            t.contains("pocket.png · 3.00 × 4.30 in · 2 × $3.00 (minimum) = $6.00"),
            "{t}"
        );
        assert!(t.contains("Total, 3 transfers: "), "{t}");
    }
}
