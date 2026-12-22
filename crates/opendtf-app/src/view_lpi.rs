//! The Print LPI test sheet dialog (Printer menu and the Halftone &
//! knockout panel's footer). State and logic: `lpi.rs`.

use opendtf_rip::art_halftone::Pattern;
use opendtf_rip::lpi_sheet::{ANGLES, Ink, LPIS};
use rune::{El, SurfaceFit, col, el, row, text};
use rune_kit::{Button, ButtonVariant, Dialog, Kit};

use crate::cost::{fmt_ml, fmt_secs};
use crate::view::{c, muted, txt};
use crate::view_kit::{self, Segmented};
use crate::{State, lpi};

/// Width of the dialog's content.
const BODY_W: f32 = 520.0 - 32.0;

pub fn dialog(s: &State, k: &Kit, layer: &mut Vec<El>) {
    if !s.lpi.open {
        return;
    }
    let t = s.lpi.test;
    let pic_h = (BODY_W * lpi::HEIGHT_MM / lpi::WIDTH_MM).round();
    let picture = el()
        .key("lpi-picture")
        .role("img")
        .label("The LPI test sheet: six columns of 15 to 65 lpi, rows of 5, 25, 50 and 80 % tone, and an alignment box")
        .size(BODY_W, pic_h)
        .radius(6.0)
        .clip_rounded(6.0)
        // Film-like backing that shows the ink: light under black, dark
        // under white (fixed colors in both themes).
        .fill(if t.ink == Ink::WhiteOnly {
            rune::Color::srgb(0x2a2d34)
        } else {
            rune::Color::srgb(0xeeeeea)
        })
        .child(
            el().size(BODY_W, pic_h)
                .pixels_fit(&s.lpi_preview(), SurfaceFit::Stretch),
        );
    let shapes: Vec<&str> = Pattern::ALL.iter().map(|p| p.name()).collect();
    let shape = Segmented::new(
        "lpi-shape",
        &shapes,
        Some(t.pattern.index()),
        |s: &mut State, i| s.lpi.test.pattern = Pattern::from_index(i),
    );
    let angles: Vec<String> = ANGLES.iter().map(|a| format!("{a}°")).collect();
    let angle_names: Vec<&str> = angles.iter().map(String::as_str).collect();
    let angle = Segmented::new(
        "lpi-angle",
        &angle_names,
        ANGLES.iter().position(|a| (*a - t.angle_deg).abs() < 0.01),
        |s: &mut State, i| s.lpi.test.angle_deg = ANGLES[i.min(1)],
    );
    let ink = Segmented::new(
        "lpi-ink",
        &["Black on white", "White only", "CMYK gray"],
        Ink::ALL.iter().position(|i| *i == t.ink),
        |s: &mut State, i| s.lpi.test.ink = Ink::ALL[i.min(2)],
    )
    .help(0, Ink::BlackOnWhite.name())
    .help(1, "White ink alone: how fine the underbase's own dots hold")
    .help(2, "CMYK ink, no white underbase");
    let e = s.lpi_estimate();
    let held = s.prefs.prefs.lpi_held;
    let mut held_names = vec!["Not set".to_string()];
    held_names.extend(LPIS.iter().map(|l| format!("{l:.0}")));
    let held_refs: Vec<&str> = held_names.iter().map(String::as_str).collect();
    let held_seg = Segmented::new(
        "lpi-held",
        &held_refs,
        Some(held.map_or(0, |h| {
            LPIS.iter()
                .position(|l| (*l - h).abs() < 0.5)
                .map_or(0, |i| i + 1)
        })),
        |s: &mut State, i| s.set_lpi_held(if i == 0 { None } else { Some(LPIS[i - 1]) }),
    )
    .help(0, "Not tested yet: no warning")
    .help(
        3,
        "After pressing, the finest column whose dots all held; finer screens get a warning",
    );
    let fact = |name: &str, v: String| {
        row()
            .gap(6.0)
            .center_y()
            .child(text(name.to_string()).font(view_kit::BODY).color(muted()))
            .child(text(v).font(view_kit::NUM).color(txt()))
    };
    let estimate = row()
        .key("lpi-estimate")
        .w_full()
        .gap(16.0)
        .center_y()
        .padding(10.0)
        .radius(8.0)
        .fill(c(0x1b1f27))
        .child(fact(
            "Size",
            format!(
                "{} × {}",
                s.fmt_len(lpi::WIDTH_MM),
                s.fmt_len(lpi::HEIGHT_MM)
            ),
        ))
        .child(fact("Film", s.fmt_len(e.film_mm as f32)))
        .child(fact("Ink", fmt_ml(e.ink_total_ml())))
        .child(fact("Time", fmt_secs(e.secs)));
    let row_of = |name: &str, seg: Segmented| {
        row()
            .w_full()
            .gap(10.0)
            .center_y()
            .child(
                row()
                    .w(110.0)
                    .child(text(name.to_string()).font(view_kit::BODY).color(muted())),
            )
            .child(col().grow(1.0).shrink().min_w(0.0).child(seg.build()))
    };
    let mut body = col()
        .w_full()
        .gap(10.0)
        .child(picture)
        .child(row_of("Dot shape", shape))
        .child(row_of("Angle", angle))
        .child(row_of("Ink", ink))
        .child(estimate)
        .child(view_kit::divider())
        .child(row_of("Finest that held", held_seg))
        .child(view_kit::note(
            "Print it, press it like a real transfer, and pick the finest column whose dots all held. \
             Add to sheet prints it with the sheet's white settings; Print now prints it alone with the Ink above.",
        ));
    if !s.lpi_fits() {
        body = body.child(view_kit::warn(format!(
            "The strip needs {} of film width; this film is narrower.",
            s.fmt_len(lpi::WIDTH_MM)
        )));
    }
    let footer = row()
        .w_full()
        .px(16.0)
        .py(12.0)
        .gap(8.0)
        .justify_end()
        .child(
            Button::new("Cancel")
                .variant(ButtonVariant::Ghost)
                .on_press(|s: &mut State| s.close_lpi_test())
                .build(k)
                .key("lpi-cancel"),
        )
        .child(
            Button::new("Add to sheet")
                .variant(ButtonVariant::Outline)
                .on_press(|s: &mut State| s.lpi_add_to_sheet())
                .build(k)
                .key("lpi-add"),
        )
        .child(
            Button::new("Print now")
                .variant(ButtonVariant::Contrast)
                .disabled(!s.lpi_fits() || !s.idle())
                .on_press(|s: &mut State| s.lpi_print_now())
                .build(k)
                .key("lpi-print"),
        );
    Dialog::new("lpi-test", "Print LPI test sheet")
        .description("Find the finest halftone screen your film and press hold.")
        .width(520.0)
        .fit()
        .body_padded(true)
        .open(true)
        .on_close(|s: &mut State| s.close_lpi_test())
        .child(body)
        .footer(footer)
        .build(k, layer);
}
