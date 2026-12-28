//! Halftones, knockouts and the LPI test sheet printed end to end on the
//! simulated printer: the RIP's output (every dot shape, the shared screen
//! of Both, a fade curve, the LPI strip) composed, woven and streamed through
//! the real driver and wire protocol to the simulated board
//! ([`opendtf_usb::sim_wire`]), which checks its own rules (travel range,
//! interlocks, pump with moving motors, arming, flash writes). No test opens
//! USB.

use std::sync::Arc;
use std::time::{Duration, Instant};

use image::{Rgba, RgbaImage};
use opendtf_protocol::weave::WhiteVolume;
use opendtf_rip::art_halftone::FadeCurve;
use opendtf_rip::knockout;
use opendtf_usb::maint::is_flash;
use opendtf_usb::sim_wire::sim_printer;

use crate::look::Look;
use crate::print::{self, SheetItem};
use crate::render::Settings;
use crate::{FM, Item, SHAPES, State, Tool};

/// A design with every tone: a dark-to-light ramp across, a colored disc,
/// a black (shirt-colored) band and a transparent corner. 1.5 × 0.5 in.
fn art() -> RgbaImage {
    RgbaImage::from_fn(450, 150, |x, y| {
        if x < 40 && y < 40 {
            return Rgba([0, 0, 0, 0]);
        }
        if y > 120 {
            return Rgba([0, 0, 0, 255]);
        }
        let (dx, dy) = (x as f32 - 300.0, y as f32 - 60.0);
        if dx.hypot(dy) < 45.0 {
            return Rgba([220, 60, 40, 255]);
        }
        let v = (x * 255 / 449) as u8;
        Rgba([v, v, v, 255])
    })
}

/// The design with look `look` on a black shirt, the shared screen set by
/// `screen`, made at full resolution as the print takes it.
fn designed(look: Look, screen: impl FnOnce(&mut crate::Halftone)) -> Arc<RgbaImage> {
    let mut s = State::default();
    s.items.push(Item::new("design", art(), 1.5 * 25.4));
    s.tool = Tool::Halftone;
    s.select(Some(0));
    s.set_shirt(Some(knockout::BLACK));
    s.halftone_live(true, screen);
    s.set_look(look);
    assert_eq!(s.look(), look);
    s.items[0].process_now();
    let img = s.items[0].image.clone();
    assert!(img.pixels().any(|p| p.0[3] == 255), "something prints");
    // Halftone and knockout never leave partial alpha behind.
    assert!(
        img.pixels().all(|p| p.0[3] == 0 || p.0[3] == 255),
        "solid or clear only"
    );
    img
}

/// Prepare `items` (a 13 in roll, normal white) and print them on a fresh
/// simulated printer; returns the number of passes printed.
fn print_on_sim(name: &str, prep: print::Prepared) -> usize {
    assert!(prep.plan.printable(), "{name}: {:?}", prep.plan.blocker);
    let planned = prep.passes.len();
    assert!(planned > 0, "{name}: no passes");
    let feeds: u64 = prep.feeds.iter().map(|&f| f as u64).sum();
    let (p, sim) = sim_printer(13_000);
    let progress = print::start_on(prep, p).unwrap();
    let t = Instant::now();
    let r = loop {
        if let Some(r) = progress.lock().unwrap().finished.clone() {
            break r;
        }
        assert!(t.elapsed() < Duration::from_secs(180), "{name}: hung");
        std::thread::sleep(Duration::from_millis(5));
    };
    let done = progress.lock().unwrap().done;
    assert!(r.is_ok(), "{name}: {r:?}");
    let s = sim.lock().unwrap();
    assert!(s.violations.is_empty(), "{name}: {:?}", s.violations);
    if let Err(e) = s.safe_at_rest() {
        panic!("{name}: {e}");
    }
    assert!(
        s.writes.iter().all(|w| !is_flash(w.addr)),
        "{name}: flash written"
    );
    assert!(
        s.x_min >= -50.0 && s.x_max <= 13_000.0,
        "{name}: travel {}..{}",
        s.x_min,
        s.x_max
    );
    // Every planned pass printed once, the film fed as planned.
    assert_eq!(s.passes_done.len(), planned, "{name}");
    assert_eq!(done, planned, "{name}");
    let fed: u64 = s.feeds.iter().map(|&f| f as u64).sum();
    assert_eq!(fed, feeds, "{name}: film fed");
    planned
}

fn sheet(img: Arc<RgbaImage>) -> print::Prepared {
    let w_mm = 1.5 * 25.4;
    let h_mm = w_mm * img.height() as f32 / img.width() as f32;
    let it = SheetItem {
        image: img,
        x_mm: 5.0,
        y_mm: 3.0,
        w_mm,
        h_mm,
        settings: Settings {
            width_mm: w_mm,
            ..Default::default()
        },
        name: String::new(),
    };
    let margin = State::default().print.margin_mm;
    print::prepare_with(&[it], 330.2, true, margin, WhiteVolume::Normal, 13_000).unwrap()
}

#[test]
fn every_dot_shape_prints_on_the_simulator() {
    let mut passes = Vec::new();
    for (i, name) in SHAPES.iter().enumerate() {
        let img = designed(Look::Halftone, |h| {
            h.pattern = i;
            h.lpi = 35.0;
            h.angle = 22.5;
        });
        passes.push(print_on_sim(name, sheet(img)));
    }
    // The same design and size: about the same passes whatever the shape
    // (a pass more or less where the first or last inked row moves).
    let (lo, hi) = (passes.iter().min().unwrap(), passes.iter().max().unwrap());
    assert!(hi - lo <= 2, "{passes:?}");
    assert!(passes[0] < 200, "{passes:?}");
}

#[test]
fn both_with_a_fade_curve_prints_on_the_simulator() {
    for (name, pattern, curve) in [
        ("both ellipse soft", 1, FadeCurve::SOFT),
        ("both diamond vintage", 2, FadeCurve::VINTAGE),
        ("both FM punchy", FM, FadeCurve::PUNCHY),
    ] {
        let img = designed(Look::Both, |h| {
            h.pattern = pattern;
            h.lpi = 45.0;
            h.curve = curve;
        });
        // The shirt-black band at the bottom drops out completely.
        let (w, h) = img.dimensions();
        let band = (h * 125 / 150..h).flat_map(|y| (w / 4..w).map(move |x| (x, y)));
        assert!(
            band.into_iter().all(|(x, y)| img.get_pixel(x, y).0[3] == 0),
            "{name}"
        );
        print_on_sim(name, sheet(img));
    }
    let img = designed(Look::Knockout, |h| {
        h.pattern = 3;
        h.curve = FadeCurve::SOFT;
    });
    print_on_sim("knockout square soft", sheet(img));
}

#[test]
fn the_lpi_test_sheet_prints_on_the_simulator() {
    let s = State::default();
    for ink in opendtf_rip::lpi_sheet::Ink::ALL {
        let mut s2 = State::default();
        s2.lpi.test.ink = ink;
        let input = crate::lpi::lpi_job(
            &s2.lpi.test,
            s2.lpi_settings(),
            s.roll_mm,
            s.print.mirror,
            s.print.margin_mm,
            s.job_weave(),
        );
        let prep = input.prepare(false, 0.0).unwrap();
        // 4 in of film: the estimate's passes at most (the weave skips
        // rows without ink, and without white there's no white shift).
        let est = s2.lpi_estimate();
        let n = prep.passes.len();
        assert!(
            n <= est.passes && n * 4 >= est.passes * 3,
            "{ink:?}: {n} vs {}",
            est.passes
        );
        print_on_sim(&format!("LPI test sheet {ink:?}"), prep);
    }
}
