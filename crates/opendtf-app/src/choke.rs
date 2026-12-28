//! The white choke test (White › Edges › Print test…, and Settings ›
//! Calibration › White edges): nine blocks, each with a different white
//! inflation, printed through the normal RIP with the sheet's own white
//! settings; then "Which block has the cleanest edges?".

use std::sync::Arc;

use opendtf_rip::choke_sheet::{self, VALUES};

use crate::render::Settings;
use crate::{PrintFlow, State, print, queue};

/// The strip is drawn at the printer's 720 dpi across (the print path makes
/// the 1440 rows).
const PRINT_DPI: f32 = 720.0;
/// Inflation limits of the White section's slider, px.
pub const INFLATE_MAX: i32 = 180;

/// The strip's size, mm.
pub const WIDTH_MM: f32 = choke_sheet::WIDTH_IN * 25.4;
#[cfg(test)]
pub const HEIGHT_MM: f32 = choke_sheet::HEIGHT_IN * 25.4;

/// The pick step after the strip printed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChokePick {
    /// The sheet's inflation when the strip printed.
    pub current: i32,
    /// The block chosen so far (its value).
    pub picked: Option<i32>,
    /// Also save it as the inflation new sheets start with.
    pub for_new_sheets: bool,
}

/// A value as the app shows it: "Choke 3 px", "0 px", "Spread 6 px".
pub fn value_text(v: i32) -> String {
    match v {
        0 => "0 px".to_string(),
        v if v < 0 => format!("Choke {} px", -v),
        v => format!("Spread {v} px"),
    }
}

/// The same with the distance: "Choke 3 px · 0.11 mm".
pub fn value_text_mm(v: i32) -> String {
    if v == 0 {
        return "0 px".to_string();
    }
    format!(
        "{} · {:.2} mm",
        value_text(v),
        v.unsigned_abs() as f32 * 25.4 / 720.0
    )
}

/// The print input: the title, the nine blocks (each with its own
/// inflation) and the value labels, at the sheet's start. Labels are white
/// ink alone, with no inflation, so they stay readable at every value.
pub fn choke_job(
    current: i32,
    base: Settings,
    roll_mm: f32,
    mirror: bool,
    margin_mm: f32,
    weave: opendtf_protocol::weave::WeaveParams,
) -> queue::JobInput {
    let mm = |inch: f32| inch * 25.4;
    let label_settings = |w_mm: f32| Settings {
        width_mm: w_mm,
        inflate_px: 0,
        white_mode: opendtf_rip::underbase::WhiteMode::UnderColor,
        spot_white: None,
        dark_reduce: 0.0,
        black_knockout: 0.0,
        white_screen: None,
        color: None,
        ..base.clone()
    };
    let mut sheet = Vec::new();
    let title = choke_sheet::title(current, PRINT_DPI, PRINT_DPI);
    let x0 = 0.0;
    sheet.push((
        print::SheetItem {
            image: Arc::new(title),
            x_mm: x0,
            y_mm: 0.0,
            w_mm: WIDTH_MM,
            h_mm: mm(choke_sheet::LABEL_H_IN),
            settings: label_settings(WIDTH_MM),
            name: "Choke test".into(),
        },
        None,
    ));
    let block = Arc::new(choke_sheet::block(PRINT_DPI, PRINT_DPI));
    for (i, &v) in VALUES.iter().enumerate() {
        sheet.push((
            print::SheetItem {
                image: block.clone(),
                x_mm: x0 + mm(choke_sheet::block_x(i)),
                y_mm: mm(choke_sheet::block_y()),
                w_mm: mm(choke_sheet::BLOCK_W_IN),
                h_mm: mm(choke_sheet::BLOCK_H_IN),
                settings: Settings {
                    width_mm: mm(choke_sheet::BLOCK_W_IN),
                    inflate_px: v,
                    ..base.clone()
                },
                name: "Choke test".into(),
            },
            None,
        ));
    }
    sheet.push((
        print::SheetItem {
            image: Arc::new(choke_sheet::values(PRINT_DPI, PRINT_DPI)),
            x_mm: x0,
            y_mm: mm(choke_sheet::values_y()),
            w_mm: WIDTH_MM,
            h_mm: mm(choke_sheet::LABEL_H_IN),
            settings: label_settings(WIDTH_MM),
            name: "Choke test".into(),
        },
        None,
    ));
    queue::JobInput {
        sheet,
        roll_mm,
        mirror,
        margin_mm,
        weave,
    }
}

impl State {
    /// The white settings the blocks print with: the sheet's, with white on
    /// (a test of the white edge needs white), spot white read as "under
    /// color" (a generated strip has no spot channel).
    pub fn choke_settings(&self) -> Settings {
        let mut s = Settings {
            width_mm: WIDTH_MM,
            mirror: false,
            dot_max: self.print.dot_max,
            inflate_px: self.print.inflate_px,
            ink_volume: self.print.ink_volume,
            white_mode: self.white_mode(),
            spot_white: None,
            spot_invert: false,
            large_drops: self.print.large_drops,
            dark_reduce: self.print.dark_reduce,
            black_knockout: self.print.black_knockout,
            color: None,
            white_screen: self.print.white_screen,
            builtin_color: self.builtin_color(),
            builtin_scale: self.builtin_scale(),
            three_drops: self.print_mode().drops == 3,
            smooth_edges: true,
            resample: opendtf_rip::resample::Kernel::Triangle,
            pure_colors: false,
        };
        if s.white_mode == opendtf_rip::underbase::WhiteMode::SpotChannel {
            s.white_mode = opendtf_rip::underbase::WhiteMode::UnderColor;
        }
        s
    }

    /// The strip fits across the film.
    pub fn choke_fits(&self) -> bool {
        self.gang_width() + 0.5 >= WIDTH_MM
    }

    /// Print test…: Settings closes, the strip is prepared, then the usual
    /// confirmation opens. The sheet itself is left as it is.
    pub fn request_choke_test(&mut self) {
        if self.refuse_printer_off() {
            return;
        }
        if !self.idle() {
            self.message = Some("The printer is busy. Try again when it's idle.".into());
            return;
        }
        if !self.choke_fits() {
            self.message = Some(format!(
                "The white choke test needs {} of film width.",
                self.fmt_len(WIDTH_MM)
            ));
            return;
        }
        self.prefs.open = false;
        self.banner = None;
        self.print_flow = PrintFlow::Preparing;
        let current = self.print.inflate_px;
        let job = (
            current,
            self.choke_settings(),
            self.roll_mm,
            self.print.mirror,
            self.print.margin_mm,
            self.job_weave(),
            self.auto_cut(),
        );
        self.prepare_job.request(
            job,
            |(current, settings, roll_mm, mirror, margin_mm, weave, cut)| {
                let mut p = choke_job(current, settings, roll_mm, mirror, margin_mm, weave)
                    .prepare(cut, 0.0)?;
                p.plan.choke_test = Some(current);
                Ok(p)
            },
        );
    }

    /// The strip printed: ask which block is cleanest.
    pub fn choke_printed(&mut self, current: i32) {
        self.choke_pick = Some(ChokePick {
            current,
            picked: None,
            for_new_sheets: true,
        });
    }

    pub fn choke_choose(&mut self, v: i32) {
        if let Some(p) = &mut self.choke_pick {
            p.picked = Some(v);
        }
    }

    pub fn choke_toggle_new_sheets(&mut self) {
        if let Some(p) = &mut self.choke_pick {
            p.for_new_sheets = !p.for_new_sheets;
        }
    }

    /// Set this sheet's inflation to the picked block (one undo step) and,
    /// if asked, the inflation new sheets start with.
    pub fn choke_apply(&mut self) {
        let Some(ChokePick {
            picked: Some(v),
            for_new_sheets,
            ..
        }) = self.choke_pick
        else {
            return;
        };
        self.choke_pick = None;
        let v = v.clamp(-INFLATE_MAX, INFLATE_MAX);
        self.set_print(|p| p.inflate_px = v);
        if for_new_sheets {
            self.set_prefs(|p| p.inflate_px = v);
        }
        crate::support::info(format!(
            "white choke test: inflation set to {v} (new sheets too: {for_new_sheets})"
        ));
        self.message = Some(if for_new_sheets {
            format!(
                "White inflation: {}, for this sheet and new sheets.",
                value_text(v)
            )
        } else {
            format!("White inflation for this sheet: {}.", value_text(v))
        });
    }

    pub fn choke_dismiss(&mut self) {
        self.choke_pick = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picking_a_block_sets_the_sheet_and_optionally_new_sheets() {
        let mut s = State::new();
        s.print.inflate_px = 4;
        s.choke_printed(4);
        s.choke_apply();
        assert!(s.choke_pick.is_some(), "nothing picked: nothing set");
        s.choke_choose(-3);
        s.choke_toggle_new_sheets();
        s.choke_apply();
        assert_eq!(s.print.inflate_px, -3);
        assert_eq!(s.prefs.prefs.inflate_px, 0, "new sheets untouched");
        assert_eq!(s.choke_pick, None);

        s.choke_printed(-3);
        s.choke_choose(6);
        s.choke_apply();
        assert_eq!(s.print.inflate_px, 6);
        assert_eq!(s.prefs.prefs.inflate_px, 6);
        // New sheets start with it.
        s.print.inflate_px = 0;
        s.apply_prefs_defaults();
        assert_eq!(s.print.inflate_px, 6);
    }

    #[test]
    fn each_block_carries_its_own_inflation_and_labels_none() {
        let s = State::new();
        let mut base = s.choke_settings();
        base.inflate_px = 5;
        let job = choke_job(5, base, 330.0, false, 105.0, s.print.weave());
        assert_eq!(job.sheet.len(), VALUES.len() + 2);
        let infl: Vec<i32> = job.sheet[1..=VALUES.len()]
            .iter()
            .map(|(it, _)| it.settings.inflate_px)
            .collect();
        assert_eq!(infl, VALUES.to_vec());
        assert_eq!(job.sheet[0].0.settings.inflate_px, 0);
        assert_eq!(job.sheet.last().unwrap().0.settings.inflate_px, 0);
        // Blocks sit side by side, inside the strip.
        for (it, _) in &job.sheet {
            assert!(it.x_mm + it.w_mm <= WIDTH_MM + 0.01);
            assert!(it.y_mm + it.h_mm <= HEIGHT_MM + 0.01);
        }
    }

    #[test]
    fn the_strip_prepares_with_white_and_marks_the_plan() {
        let s = State::new();
        let job = choke_job(0, s.choke_settings(), 330.0, false, 105.0, s.print.weave());
        let mut p = job.prepare(false, 0.0).expect("prepares");
        p.plan.choke_test = Some(0);
        assert!(p.plan.printable(), "{:?}", p.plan.blocker);
        assert!(p.plan.film_mm < 80.0, "{}", p.plan.film_mm);
        assert!(p.plan.max_target <= opendtf_protocol::motion::TRAVEL_CEILING);
    }

    #[test]
    fn values_read_as_choke_or_spread() {
        assert_eq!(value_text(-3), "Choke 3 px");
        assert_eq!(value_text(0), "0 px");
        assert_eq!(value_text(12), "Spread 12 px");
        assert_eq!(value_text_mm(-3), "Choke 3 px · 0.11 mm");
    }
}
