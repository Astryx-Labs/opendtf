//! The File › Customer proof… dialog: the shirt, placement and what goes on
//! the page on the left, the page itself on the right. State and drawing:
//! `proof.rs`.

use rune::{El, SurfaceFit, Tx, col, el, row, text};
use rune_kit::{Button, ButtonVariant, Checkbox, Dialog, Kit, TextInput};

use crate::State;
use crate::garment_ui::{self, Where};
use crate::proof::{Format, Placement, ProofPrefs};
use crate::view::{c, muted, txt};
use crate::view_kit::{self, Segmented};

const WIDTH: f32 = 880.0;
const LEFT_W: f32 = 360.0;
const PAGE_H: f32 = 520.0;

fn group(name: &str) -> El {
    view_kit::group_label(name)
}

fn settings(s: &State, k: &Kit, layer: &mut Vec<El>, p: &ProofPrefs) -> El {
    let names: Vec<&str> = Placement::ALL.iter().map(|x| x.name()).collect();
    let placement = Segmented::new(
        "proof-placement",
        &names,
        Placement::ALL.iter().position(|x| *x == p.placement),
        |s: &mut State, i| s.set_proof(|p| p.placement = Placement::ALL[i.min(2)]),
    )
    .help(0, "About 12 in wide, centered on the chest")
    .help(1, "About 4 in wide, on the wearer's left")
    .help(2, "About 12 in wide, below the collar")
    .build();
    let check = |key: &str, name: &str, on: bool, f: fn(&mut ProofPrefs)| {
        Checkbox::new(on)
            .label(name.to_string())
            .on_toggle(move |s: &mut State| s.set_proof(f))
            .build(k)
            .key(key.to_string())
    };
    let priced = s.proof_price(s.proof.item).is_some();
    let price_name = if priced {
        "Price (from your pricing)"
    } else {
        "Price (set up Settings › Costs & pricing)"
    };
    let mut body = col()
        .w(LEFT_W)
        .gap(10.0)
        .child(group("Shirt"))
        .child(garment_ui::control(s, k, layer, Where::Proof, 24.0))
        .child(group("Placement"))
        .child(placement)
        .child(group("On the page"))
        .child(check("proof-size", "Print size", p.size, |p| {
            p.size = !p.size
        }))
        .child(check("proof-price", price_name, p.price, |p| {
            p.price = !p.price
        }))
        .child(check("proof-approval", "Approval line", p.approval, |p| {
            p.approval = !p.approval
        }))
        .child(check("proof-dots", "Halftone dots up close", p.dots, |p| {
            p.dots = !p.dots
        }))
        .child(view_kit::divider())
        .child(view_kit::label("Shop name"))
        .child(
            TextInput::new(&s.proof.shop)
                .label("Shop name")
                .placeholder("Your shop's name")
                .on_edit(|s: &mut State| &mut s.proof.shop)
                .on_action(|s: &mut State, _: &mut Tx| s.commit_proof_text())
                .on_blur(|s: &mut State, _: &mut Tx| s.commit_proof_text())
                .width(None)
                .build(k)
                .w_full()
                .key("proof-shop"),
        )
        .child(view_kit::label("Note to customer"))
        .child(
            TextInput::new(&s.proof.note)
                .label("Note to customer")
                .placeholder("A line for the customer")
                .on_edit(|s: &mut State| &mut s.proof.note)
                .on_action(|s: &mut State, _: &mut Tx| s.commit_proof_text())
                .on_blur(|s: &mut State, _: &mut Tx| s.commit_proof_text())
                .width(None)
                .build(k)
                .w_full()
                .key("proof-note"),
        );
    // A design much wider than the placement's usual print area.
    if let Some(it) = s.items.get(s.proof.item) {
        let (_, _, area) = p.placement.area();
        let w = it.w_mm / 25.4;
        if w > area * 1.25 {
            body = body.child(
                view_kit::note(format!(
                    "{} is wide for a {} (usually about {area:.0} in). The proof shows it at its real size.",
                    s.fmt_len(it.w_mm),
                    p.placement.name().to_lowercase()
                ))
                .key("proof-wide"),
            );
        }
    }
    body
}

fn page(s: &State) -> El {
    let mut frame = el()
        .key("proof-page")
        .role("img")
        .label("Preview of the proof page")
        .w_full()
        .h(PAGE_H)
        .radius(8.0)
        .clip_rounded(8.0)
        .fill(c(0x121419))
        .border(1.0, view_kit::line())
        .center();
    frame = match &s.proof.preview {
        Some(px) => frame.child(
            el().w_full()
                .h_full()
                .padding(10.0)
                .child(el().w_full().h_full().pixels_fit(px, SurfaceFit::Fit)),
        ),
        None => frame.child(view_kit::label("Preparing the proof…")),
    };
    let size = if s.inch { "Letter" } else { "A4" };
    col()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .gap(6.0)
        .child(frame)
        .child(
            text(format!(
                "{size} page · {}",
                if s.proof_current() {
                    "as it will be saved"
                } else {
                    "updating…"
                }
            ))
            .font(view_kit::CAPTION)
            .color(muted())
            .key("proof-caption"),
        )
}

pub fn dialog(s: &State, k: &Kit, layer: &mut Vec<El>) {
    if !s.proof.open {
        return;
    }
    let p = s.proof_prefs().clone();
    let mut body = col().w_full().gap(12.0).child(
        row()
            .w_full()
            .gap(20.0)
            .child(settings(s, k, layer, &p))
            .child(page(s)),
    );
    match &s.proof.done {
        Some(Ok(path)) => {
            let path = path.clone();
            body = body.child(
                row()
                    .key("proof-done")
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .child(
                        text(format!("Saved {}", path.display()))
                            .font(view_kit::BODY)
                            .color(c(0x4cc38a))
                            .grow(1.0)
                            .shrink()
                            .min_w(0.0)
                            .wrap(),
                    )
                    .child(
                        Button::new(crate::export::reveal_label())
                            .variant(ButtonVariant::Outline)
                            .on_press(move |_: &mut State| crate::export::reveal(&path))
                            .build(k)
                            .key("proof-reveal"),
                    ),
            );
        }
        Some(Err(e)) => body = body.child(view_kit::warn(e.clone()).key("proof-error")),
        None => {}
    }
    let names: Vec<&str> = Format::ALL.iter().map(|f| f.name()).collect();
    let format = Segmented::new(
        "proof-format",
        &names,
        Format::ALL.iter().position(|f| *f == p.format),
        |s: &mut State, i| s.set_proof(|p| p.format = Format::ALL[i.min(2)]),
    )
    .help(0, "One page with sharp text, for email or printing")
    .help(1, "An image for a text message or chat")
    .help(2, "A lossless image")
    .hug()
    .build();
    let footer = row()
        .w_full()
        .px(16.0)
        .py(12.0)
        .gap(8.0)
        .center_y()
        .child(
            text("Format".to_string())
                .font(view_kit::BODY)
                .color(muted()),
        )
        .child(format)
        .child(el().grow(1.0))
        .child(
            Button::new("Cancel")
                .variant(ButtonVariant::Ghost)
                .on_press(|s: &mut State| s.close_proof())
                .build(k)
                .key("proof-cancel"),
        )
        .child(
            Button::new(if s.proof.saving {
                "Saving…"
            } else {
                "Save proof…"
            })
            .variant(ButtonVariant::Contrast)
            .disabled(s.proof.saving)
            .on_press(|s: &mut State, tx: &mut Tx| s.request_save_proof(tx))
            .build(k)
            .key("proof-save"),
        );
    let _ = txt;
    Dialog::new("proof", "Customer proof")
        .description("A page to send your customer for approval before you print")
        .width(WIDTH)
        .fit()
        .body_padded(true)
        .open(true)
        .on_close(|s: &mut State| s.close_proof())
        .child(body)
        .footer(footer)
        .build(k, layer);
}

#[cfg(test)]
mod tests {
    use crate::{Item, State};
    use rune::{Env, Runtime};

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

    fn click(rt: &mut Runtime<State>, key: &str) {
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

    fn state() -> State {
        let mut s = State::default();
        s.items.push(Item::new(
            "tiger.png",
            image::RgbaImage::from_pixel(600, 860, image::Rgba([200, 30, 30, 255])),
            6.0 * 25.4,
        ));
        crate::scenes::render_all_now(&mut s);
        s
    }

    /// From the layers panel's right-click menu; the dialog's controls; the
    /// shirt picked there is the preview's too.
    #[test]
    fn the_layer_menu_opens_the_proof_dialog() {
        let mut rt = Runtime::new(
            state(),
            crate::view::view,
            (1440.0, 900.0),
            Env::new(true, 1.0),
        );
        settle(&mut rt);
        let r = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("item-0"))
            .unwrap()
            .rect;
        let (x, y) = (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
        rt.pointer_move(x, y);
        rt.secondary_down(x, y);
        rt.secondary_up(x, y);
        settle(&mut rt);
        click(&mut rt, "item-menu-proof");
        assert!(rt.state.proof.open);
        for k in [
            "proof-shirt",
            "proof-shirt-rainbow",
            "proof-placement",
            "proof-size",
            "proof-price",
            "proof-approval",
            "proof-dots",
            "proof-shop",
            "proof-note",
            "proof-page",
            "proof-format",
            "proof-save",
        ] {
            assert!(has(&rt, k), "{k}");
        }
        assert!(!has(&rt, "proof-shirt-0"), "no film on a proof");
        click(&mut rt, "proof-shirt-2");
        assert_eq!(rt.state.proof.shirt, opendtf_rip::knockout::WHITE);
        assert_eq!(rt.state.print.garment, Some(opendtf_rip::knockout::WHITE));
        click(&mut rt, "proof-placement-1");
        assert_eq!(
            rt.state.prefs.prefs.proof.placement,
            crate::proof::Placement::LeftChest
        );
        assert!(has(&rt, "proof-wide"), "6 in is wide for a left chest");
        click(&mut rt, "proof-format-2");
        assert_eq!(rt.state.prefs.prefs.proof.format, crate::proof::Format::Png);
        click(&mut rt, "proof-cancel");
        assert!(!rt.state.proof.open);
    }
}
