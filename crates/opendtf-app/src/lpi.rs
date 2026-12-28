//! Printer › Print LPI test sheet… (also the Halftone & knockout panel's
//! footer): a generated 11 × 4 in strip of halftone patches at 15–65 lpi
//! ([`opendtf_rip::lpi_sheet`]) to find the finest screen a film and press
//! hold. It can go onto the sheet as a design or print on its own through
//! the normal print path (the Print dialog, its checks and confirmation).
//!
//! The finest frequency that held is saved in the preferences; the panel's
//! Screen section warns when a design's screen is finer.

use std::cell::RefCell;
use std::sync::Arc;

use image::RgbaImage;
use opendtf_rip::lpi_sheet::{self, Ink, LpiTest};
use rune::Pixels;

use crate::cost::{self, Estimate};
use crate::render::Settings;
use crate::{Item, PrintFlow, State, print, queue};

/// The strip's size, mm.
pub const WIDTH_MM: f32 = lpi_sheet::WIDTH_IN * 25.4;
pub const HEIGHT_MM: f32 = lpi_sheet::HEIGHT_IN * 25.4;
/// The resolution the strip is drawn at to print: the printer's 720 dpi
/// across (the print path makes the 1440 rows).
const PRINT_DPI: f32 = 720.0;
/// The resolution of the dialog's picture and the ink estimate.
const PREVIEW_DPI: f32 = 100.0;
/// The design's name on the sheet.
pub const NAME: &str = "LPI test sheet";

/// The dialog's state (not saved, except the finest frequency, which lives
/// in the preferences).
#[derive(Default)]
pub struct LpiUi {
    pub open: bool,
    pub test: LpiTest,
    /// The dialog's picture of the strip, for the settings it was made with.
    preview: RefCell<Option<(LpiTest, Pixels)>>,
    /// The estimate, for the test and the sheet settings it was made with.
    est: RefCell<Option<(LpiTest, crate::Print, Estimate)>>,
}

/// The strip for `t` at `dpi` (square pixels).
pub fn image(t: &LpiTest, dpi: f32) -> RgbaImage {
    lpi_sheet::render(t, dpi, dpi)
}

impl State {
    /// Open the dialog; from the panel it starts on the design's dot shape.
    pub fn open_lpi_test(&mut self) {
        if self.refuse_printer_off() {
            return;
        }
        let h = self.halftone_shown();
        if h.pattern < crate::FM {
            self.lpi.test.pattern = opendtf_rip::art_halftone::Pattern::from_index(h.pattern);
        }
        self.lpi.open = true;
    }

    pub fn close_lpi_test(&mut self) {
        self.lpi.open = false;
    }

    /// The settings the strip prints with: the sheet's ink, drops and
    /// color, with white set by the Ink choice (a white underbase under
    /// black, white alone, or no white at all), never reduced under dark
    /// colors, so the test shows the dots themselves.
    pub fn lpi_settings(&self) -> Settings {
        let mut s = Settings {
            width_mm: WIDTH_MM,
            mirror: false,
            dot_max: self.print.dot_max,
            inflate_px: self.print.inflate_px,
            ink_volume: self.print.ink_volume,
            white_mode: opendtf_rip::underbase::WhiteMode::UnderColor,
            spot_white: None,
            spot_invert: false,
            large_drops: self.print.large_drops,
            dark_reduce: 0.0,
            black_knockout: 0.0,
            color: None,
            white_screen: None,
            builtin_color: self.builtin_color(),
            builtin_scale: self.builtin_scale(),
            three_drops: self.print_mode().drops == 3,
            smooth_edges: true,
            resample: opendtf_rip::resample::Kernel::Triangle,
            pure_colors: false,
        };
        if self.lpi.test.ink == Ink::CmykGray {
            // No white: as the sheet's White off does it.
            s.dark_reduce = 1.0;
            s.black_knockout = 1.0;
        }
        s
    }

    /// The dialog's picture (cached).
    pub fn lpi_preview(&self) -> Pixels {
        let t = self.lpi.test;
        let mut c = self.lpi.preview.borrow_mut();
        if let Some((k, p)) = &*c
            && *k == t
        {
            return p.clone();
        }
        let img = image(&t, PREVIEW_DPI);
        let p = Pixels::from_rgba(img.width(), img.height(), img.into_raw());
        *c = Some((t, p.clone()));
        p
    }

    /// Film, ink, passes and time of printing the strip, with the sheet's
    /// weave, from the RIP's own ink measurement (cached).
    pub fn lpi_estimate(&self) -> Estimate {
        let t = self.lpi.test;
        if let Some((k, p, e)) = &*self.lpi.est.borrow()
            && *k == t
            && *p == self.print
        {
            return *e;
        }
        let img = image(&t, PREVIEW_DPI);
        let weave = self.print.weave();
        let mut pl = [0f64; 5];
        if let Ok(r) = crate::render::render(&img, self.lpi_settings()) {
            let dev_px = (WIDTH_MM as f64 / 25.4 * 720.0)
                * (HEIGHT_MM as f64 / 25.4 * self.print_mode().dpi_y as f64);
            for (c, v) in pl.iter_mut().enumerate() {
                *v = r.ink.pl_per_px[c] as f64 * dev_px;
            }
        }
        let passes = cost::passes_for(HEIGHT_MM as f64, weave);
        let e = Estimate {
            ink_ml: cost::fired_ml(pl, weave.white),
            film_mm: cost::film_for(passes, weave),
            film_width_mm: self.roll_mm as f64,
            passes,
            secs: cost::secs_for_weave(passes, weave),
        };
        *self.lpi.est.borrow_mut() = Some((t, self.print, e));
        e
    }

    /// The strip fits across the film.
    pub fn lpi_fits(&self) -> bool {
        self.gang_width() + 0.5 >= WIDTH_MM
    }

    /// Add to sheet: the strip as a design, placed like any new one (one
    /// undo step). It prints with the sheet's white settings.
    pub fn lpi_add_to_sheet(&mut self) {
        let img = image(&self.lpi.test, PRINT_DPI);
        self.checkpoint();
        let it = Item::new(NAME.to_string(), img, WIDTH_MM);
        self.push_item(it);
        let i = self.items.len() - 1;
        self.select(Some(i));
        self.lpi.open = false;
        self.message =
            Some("LPI test sheet added. It prints with the sheet's white settings.".into());
    }

    /// Print now: the strip alone, through the Print dialog (the same
    /// preparation, checks and confirmation as any sheet). The sheet itself
    /// is left as it is.
    pub fn lpi_print_now(&mut self) {
        self.jobs.ui.add_menu = false;
        if !self.idle() {
            self.message = Some("The printer is busy. Try again when it's idle.".into());
            return;
        }
        if !self.lpi_fits() {
            self.message = Some(format!(
                "The LPI test sheet needs {} of film width.",
                self.fmt_len(WIDTH_MM)
            ));
            return;
        }
        self.lpi.open = false;
        self.banner = None;
        self.print_flow = PrintFlow::Preparing;
        let job = (
            self.lpi.test,
            self.lpi_settings(),
            self.roll_mm,
            self.print.mirror,
            self.print.margin_mm,
            self.job_weave(),
            self.auto_cut(),
        );
        self.prepare_job.request(
            job,
            |(t, settings, roll_mm, mirror, margin_mm, weave, cut)| {
                lpi_job(&t, settings, roll_mm, mirror, margin_mm, weave).prepare(cut, 0.0)
            },
        );
    }

    /// The finest frequency that held (`None`: not tested), saved.
    pub fn set_lpi_held(&mut self, v: Option<f32>) {
        self.set_prefs(|p| p.lpi_held = v);
    }
}

/// The print input of the strip alone at the sheet's start (what Print now
/// prepares; the tests print it on the simulator).
pub fn lpi_job(
    t: &LpiTest,
    settings: Settings,
    roll_mm: f32,
    mirror: bool,
    margin_mm: f32,
    weave: opendtf_protocol::weave::WeaveParams,
) -> queue::JobInput {
    let it = print::SheetItem {
        image: Arc::new(image(t, PRINT_DPI)),
        x_mm: 0.0,
        y_mm: 0.0,
        w_mm: WIDTH_MM,
        h_mm: HEIGHT_MM,
        settings,
        name: "LPI test".into(),
    };
    queue::JobInput {
        sheet: vec![(it, None)],
        roll_mm,
        mirror,
        margin_mm,
        weave,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_estimate_comes_from_the_rip_and_follows_the_ink() {
        let mut s = State::default();
        let e = s.lpi_estimate();
        assert!(e.passes > 0 && e.film_mm > HEIGHT_MM as f64 * 0.9, "{e:?}");
        let black = e.ink_total_ml();
        assert!(black > 0.0, "{e:?}");
        assert!(e.ink_ml[4] > 0.0, "white under the black dots");
        s.lpi.test.ink = Ink::CmykGray;
        let gray = s.lpi_estimate();
        assert!(gray.ink_ml[4] < e.ink_ml[4] * 0.05, "no white: {gray:?}");
        s.lpi.test.ink = Ink::WhiteOnly;
        let white = s.lpi_estimate();
        let color: f64 = white.ink_ml[..4].iter().sum();
        // (Only the resampled edges of the white dots carry a trace.)
        assert!(color < white.ink_ml[4] * 0.3, "white only: {white:?}");
        assert!(color < black * 0.2, "white only: {white:?}");
        assert!(white.ink_ml[4] > 0.0);
        // Double white doubles the white.
        s.lpi.test.ink = Ink::BlackOnWhite;
        s.print.white_volume = opendtf_protocol::weave::WhiteVolume::Double;
        let double = s.lpi_estimate();
        assert!(double.ink_ml[4] > e.ink_ml[4] * 1.5, "{double:?} vs {e:?}");
    }

    #[test]
    fn add_to_sheet_places_the_strip_as_one_undo_step() {
        let mut s = State::default();
        s.open_lpi_test();
        assert!(s.lpi.open && s.lpi_fits());
        s.lpi.test.angle_deg = 45.0;
        s.lpi_add_to_sheet();
        assert!(!s.lpi.open);
        assert_eq!(s.items.len(), 1);
        let it = &s.items[0];
        assert_eq!(it.name, NAME);
        assert!((it.w_mm - WIDTH_MM).abs() < 0.01);
        assert!((it.h_mm() - HEIGHT_MM).abs() < 0.1, "{}", it.h_mm());
        assert_eq!(it.source.width(), 7920);
        assert!(s.undo());
        assert!(s.items.is_empty());
    }

    #[test]
    fn the_finest_frequency_that_held_is_saved() {
        let mut s = State::default();
        s.set_lpi_held(Some(45.0));
        assert_eq!(s.prefs.prefs.lpi_held, Some(45.0));
        let text = serde_json::to_string(&s.prefs.prefs).unwrap();
        let back: crate::prefs::Prefs = serde_json::from_str(&text).unwrap();
        assert_eq!(back.lpi_held, Some(45.0));
        s.set_lpi_held(None);
        let text = serde_json::to_string(&s.prefs.prefs).unwrap();
        assert!(!text.contains("lpi_held"));
    }
}
