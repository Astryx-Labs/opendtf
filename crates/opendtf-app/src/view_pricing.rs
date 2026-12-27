//! Settings › Costs & pricing and the cost chip's pricing popover. Model and money
//! math: `pricing.rs`.

use rune::tok::type_;
use rune::{El, Tx, col, el, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, NumberField};

use crate::State;
use crate::pricing::{self, Mode, ROUND_STEPS};
use crate::view::{c, kv, label, muted, txt};
use crate::view_kit::{self, BODY, CAPTION, Segmented};
use crate::view_prefs::{card, card_note, card_title, setting, switch};

/// A money, percent or count field (`i`: [`pricing::Fields`]).
fn field(s: &State, k: &Kit, i: usize, a11y: &str) -> El {
    let cur = s.prices.currency.clone();
    if let Some(max_dec) = pricing::money_decimals(i) {
        // Money: "$3.00", the symbol in the text, cents always shown.
        let codec = view_kit::MoneyCodec {
            cur: cur.clone(),
            max_dec,
            min: 0.0,
            max: 100_000.0,
            step: if i == 0 { 0.01 } else { 0.25 },
        };
        return NumberField::new(&s.pricing_fields.0[i])
            .label(a11y.to_string())
            .codec(codec)
            .on_edit(move |s: &mut State| &mut s.pricing_fields.0[i])
            .on_commit_text(move |s: &mut State, t: Option<&str>| {
                let v = t.and_then(|t| view_kit::money_parse(&s.prices.currency, t));
                s.commit_pricing(i, v)
            })
            .build(k)
            .key(format!("pricing-field-{i}"))
            .w(104.0);
    }
    let (suffix, decimals, step) = match i {
        6 | 7 => ("copies".to_string(), 0, 1.0),
        _ => ("%".to_string(), 0, 5.0),
    };
    let prefix = String::new();
    let mut f = NumberField::new(&s.pricing_fields.0[i])
        .label(a11y.to_string())
        .range(0.0..=100_000.0)
        .step(step)
        .decimals(decimals)
        .on_edit(move |s: &mut State| &mut s.pricing_fields.0[i])
        .on_commit(move |s: &mut State, v| s.commit_pricing(i, v));
    if !prefix.is_empty() {
        f = f.prefix(prefix);
    }
    if !suffix.is_empty() {
        f = f.suffix(suffix);
    }
    f.build(k)
        .key(format!("pricing-field-{i}"))
        .w(if matches!(i, 6 | 7) { 112.0 } else { 104.0 })
}

/// The Pricing page.
pub fn page(s: &State, k: &Kit) -> Vec<El> {
    let p = s.pricing().clone();
    let cur = s.prices.currency.clone();
    let names: Vec<&str> = Mode::ALL.iter().map(|m| m.name()).collect();
    let mode = Segmented::new(
        "pricing-mode",
        &names,
        Mode::ALL.iter().position(|m| *m == p.mode),
        |s: &mut State, i| s.set_pricing(|p| p.mode = Mode::ALL[i.min(2)]),
    )
    .help(0, "The design's size, W × H, times your rate")
    .help(
        1,
        "The design's share of the ink and film cost, plus your markup",
    )
    .help(
        2,
        "The sheet's film length times your rate, split across its designs by area",
    )
    .hug()
    .build();
    let rate = match p.mode {
        Mode::PerSqIn => setting(
            "Price per sq in",
            "Of the design's printed size, W × H.",
            field(s, k, 0, "Price per square inch"),
        ),
        Mode::Markup => setting(
            "Markup",
            "On the ink and film cost from Settings › Costs & pricing (300 % sells at 4 × cost).",
            field(s, k, 1, "Markup on cost"),
        ),
        Mode::PerFilmInch => setting(
            "Price per inch of film",
            "The sheet's length times this, shared by its designs by area.",
            field(s, k, 2, "Price per inch of film"),
        ),
    };
    let steps: Vec<String> = ROUND_STEPS
        .iter()
        .map(|c| pricing::money(&cur, *c))
        .collect();
    let step_refs: Vec<&str> = steps.iter().map(String::as_str).collect();
    let round = Segmented::new(
        "pricing-round",
        &step_refs,
        ROUND_STEPS.iter().position(|c| *c == p.round_to),
        |s: &mut State, i| s.set_pricing(|p| p.round_to = ROUND_STEPS[i.min(2)]),
    )
    .hug()
    .build();
    let transfers = card(
        Some(card_title("Transfers")),
        vec![
            setting("Priced by", "", mode),
            rate,
            setting(
                "Minimum",
                "The least one transfer costs.",
                field(s, k, 3, "Minimum price"),
            ),
            setting("Round up to", "", round),
            row().w_full().px(18.0).py(12.0).child(
                text(s.pricing_example())
                    .font(CAPTION)
                    .color(txt())
                    .w_full()
                    .wrap()
                    .key("pricing-example"),
            ),
        ],
    )
    .key("pricing-transfers");
    let t = p.tiers;
    let tier = |i: usize, name: String, from: Option<El>| -> El {
        row()
            .w_full()
            .px(18.0)
            .py(10.0)
            .gap(12.0)
            .center_y()
            .child(
                text(name)
                    .font(BODY)
                    .color(txt())
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0),
            )
            .children(from)
            .child(field(s, k, 8 + i, &format!("Tier {} discount", i + 1)))
            .child(
                text(if t[i].off_pct == 0 {
                    "full price".to_string()
                } else {
                    "off".to_string()
                })
                .font(CAPTION)
                .color(muted())
                .w(56.0),
            )
            .key(format!("pricing-tier-{i}"))
    };
    let tiers = card(
        Some(card_title("Quantity discounts")),
        vec![
            tier(0, format!("1–{} copies", t[1].from.saturating_sub(1)), None),
            tier(
                1,
                format!("{}–{} copies, from", t[1].from, t[2].from.saturating_sub(1)),
                Some(field(s, k, 6, "Tier 2 starts at")),
            ),
            tier(
                2,
                format!("{}+ copies, from", t[2].from),
                Some(field(s, k, 7, "Tier 3 starts at")),
            ),
            card_note("By the copies of each design on the sheet."),
        ],
    )
    .key("pricing-tiers");
    let shirts = card(
        Some(card_title("Finished shirts (for proofs)")),
        vec![
            setting("Blank shirt", "", field(s, k, 4, "Blank shirt price")),
            setting("Pressing", "", field(s, k, 5, "Pressing price")),
            card_note("A customer proof's price: one transfer, the blank shirt and the pressing."),
        ],
    )
    .key("pricing-shirts");
    let status = card(
        None,
        vec![setting(
            "Show prices in the status bar",
            "The sheet's price next to its cost estimate; click it for a quote.",
            switch(
                k,
                "pricing-status",
                "Show prices in the status bar",
                p.show_in_status,
                |s: &mut State| s.set_pricing(|p| p.show_in_status = !p.show_in_status),
            ),
        )],
    );
    vec![transfers, tiers, shirts, status]
}

/// One design's row in the popover, and the space between rows.
pub const LINE_H: f32 = 32.0;
pub const LINE_GAP: f32 = 6.0;
/// Rows the popover shows before its list scrolls.
pub const LINES_SHOWN: usize = 6;

/// The cost chip's popover with pricing on: the sheet's cost, price and
/// profit, each design's price, and the quote and proof buttons.
pub fn popover_body(s: &State, k: &Kit) -> El {
    let q = s.sheet_quote();
    let n = s.items.len();
    let mut body = col()
        .key("pricing-popover")
        .w_full()
        .gap(10.0)
        .padding(4.0)
        .child(
            text(format!(
                "This sheet · {n} item{}",
                if n == 1 { "" } else { "s" }
            ))
            .font(type_::TITLE)
            .color(txt()),
        )
        .child(kv("Ink and film", s.money(q.cost)).key("pricing-cost"))
        .child(
            kv(
                &format!(
                    "Your price, {} transfer{}",
                    q.transfers,
                    if q.transfers == 1 { "" } else { "s" }
                ),
                s.money(q.total()),
            )
            .key("pricing-total"),
        )
        .child(kv("Profit before labor", s.money(q.profit())).key("pricing-profit"))
        .child(el().w_full().h(1.0).fill(c(0x262a33)));
    let mut list = col().w_full().gap(LINE_GAP).key("pricing-lines");
    for (i, l) in q.lines.iter().enumerate() {
        let note = if l.at_min {
            "each (minimum)".to_string()
        } else if l.off_pct > 0 {
            format!("each ({} % off)", l.off_pct)
        } else {
            "each".to_string()
        };
        list = list.child(
            row()
                .key(format!("pricing-line-{i}"))
                .w_full()
                .h(LINE_H)
                .gap(8.0)
                .center_y()
                .child(
                    col()
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .child(text(l.name.clone()).font(BODY).color(txt()).max_lines(1))
                        .child(
                            text(format!("{} · × {}", s.fmt_size(l.w_mm, l.h_mm), l.copies))
                                .font(CAPTION)
                                .color(muted())
                                .max_lines(1),
                        ),
                )
                .child(
                    col()
                        .w(104.0)
                        .child(
                            row().w_full().child(el().grow(1.0)).child(
                                text(s.money(l.each))
                                    .font(view_kit::NUM)
                                    .color(txt())
                                    .max_lines(1),
                            ),
                        )
                        .child(
                            row()
                                .w_full()
                                .child(el().grow(1.0))
                                .child(text(note).font(CAPTION).color(muted()).max_lines(1)),
                        ),
                ),
        );
    }
    if q.lines.is_empty() {
        list = list.child(label("Add designs to price them."));
    }
    // Whole rows at rest: the list scrolls by itself, the buttons and the
    // note below always show.
    let shown = q.lines.len().clamp(1, LINES_SHOWN) as f32;
    body = body.child(
        col()
            .key("pricing-lines-scroll")
            .w_full()
            .h(shown * (LINE_H + LINE_GAP) - LINE_GAP)
            .scroll(rune::ScrollSpec {
                stick_bottom: false,
            })
            .child(list),
    );
    let small = |name: &str, key: &str| {
        Button::new(name.to_string())
            .variant(ButtonVariant::Outline)
            .control_size(ControlSize::Small)
            .disabled(q.lines.is_empty() && key != "pricing-edit")
    };
    body.child(
        row()
            .w_full()
            .gap(6.0)
            .child(
                small("Copy quote", "pricing-copy")
                    .on_press(|s: &mut State, tx: &mut Tx| {
                        tx.copy(s.quote_text(crate::queue::now_ms()));
                        s.message = Some("Copied the quote.".into());
                    })
                    .build(k)
                    .key("pricing-copy"),
            )
            .child(
                small("Customer proof…", "pricing-proof")
                    .on_press(|s: &mut State| s.open_proof())
                    .build(k)
                    .key("pricing-proof"),
            )
            .child(
                small("Edit prices", "pricing-edit")
                    .on_press(|s: &mut State| {
                        s.cost_open = false;
                        s.open_prefs();
                        s.prefs_open_page(crate::prefs::Page::Pricing);
                    })
                    .build(k)
                    .key("pricing-edit"),
            ),
    )
    .child(
        text(
            "Ink and film from the previews (≈); prices from Settings › Costs & pricing."
                .to_string(),
        )
        .font(CAPTION)
        .color(muted())
        .w_full()
        .wrap(),
    )
}

#[cfg(test)]
mod tests {
    use crate::{Item, State};
    use rune::{Env, Runtime};

    /// Ten designs: six whole rows show, the rest scroll, and the buttons
    /// and note stay below the list, inside the window.
    #[test]
    fn the_popover_shows_whole_rows_and_keeps_its_buttons() {
        let mut s = State::default();
        for i in 0..10 {
            let mut it = Item::new(
                format!("design-{i}.png"),
                image::RgbaImage::from_pixel(300, 300, image::Rgba([200, 30, 30, 255])),
                25.4 + i as f32 * 10.0,
            );
            it.y_mm = i as f32 * 60.0;
            s.items.push(it);
        }
        crate::scenes::render_all_now(&mut s);
        s.set_pricing(|p| p.show_in_status = true);
        s.cost_open = true;
        let mut rt = Runtime::new(s, crate::view::view, (1440.0, 900.0), Env::new(true, 1.0));
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
        let els = rt.elements();
        let rect = |key: &str| {
            els.iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("no {key}"))
                .rect
        };
        let view = rect("pricing-lines-scroll");
        let want = super::LINES_SHOWN as f32 * (super::LINE_H + super::LINE_GAP) - super::LINE_GAP;
        assert!((view[3] - want).abs() < 0.5, "{view:?}");
        let bottom = view[1] + view[3];
        let last = rect(&format!("pricing-line-{}", super::LINES_SHOWN - 1));
        assert!(last[1] + last[3] <= bottom + 0.5, "the sixth row is whole");
        let next = rect(&format!("pricing-line-{}", super::LINES_SHOWN));
        assert!(next[1] >= bottom - 0.5, "the seventh starts below the fold");
        for key in ["pricing-copy", "pricing-proof", "pricing-edit"] {
            let r = rect(key);
            assert!(r[1] >= bottom && r[1] + r[3] <= 900.0, "{key}: {r:?}");
        }
    }
}
