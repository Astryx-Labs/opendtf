//! Settings › Calibration › Two-way alignment › Print test…: the test strip
//! (`print::align_test_job`), then "Which block's lines are straight?".

use opendtf_protocol::pass::{ALIGN_RANGE, PrintSpeed, clamp_home_adjust};

use crate::State;

/// The pick step after the strip printed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AlignPick {
    pub speed: PrintSpeed,
    /// The setting the strip was printed around.
    pub current: i32,
    /// The block chosen so far (its value).
    pub picked: Option<i32>,
}

impl AlignPick {
    /// The values the strip's blocks are labelled with, in order.
    pub fn values(&self) -> Vec<i32> {
        (-ALIGN_RANGE..=ALIGN_RANGE)
            .map(|d| clamp_home_adjust(self.current + d))
            .collect()
    }
}

impl State {
    /// Print test… for a speed: Settings closes, the usual confirmation opens.
    pub fn request_align_test(&mut self, speed: PrintSpeed) {
        if self.refuse_printer_off() || !self.idle() {
            return;
        }
        self.banner = None;
        let current = self.prefs.prefs.bidi_adjust_for(speed);
        self.print_flow =
            crate::PrintFlow::Confirm(Box::new(crate::print::align_test_job(speed, current)));
    }

    /// The strip printed: ask which block lined up.
    pub fn align_printed(&mut self, speed: PrintSpeed, current: i32) {
        self.align_pick = Some(AlignPick {
            speed,
            current,
            picked: None,
        });
    }

    pub fn align_choose(&mut self, v: i32) {
        if let Some(p) = &mut self.align_pick {
            p.picked = Some(v);
        }
    }

    /// Set the speed's alignment to the picked block.
    pub fn align_apply(&mut self) {
        let Some(AlignPick {
            speed,
            picked: Some(v),
            ..
        }) = self.align_pick
        else {
            return;
        };
        self.align_pick = None;
        let v = clamp_home_adjust(v);
        self.set_prefs(|p| p.bidi_adjust[speed as usize] = v);
        crate::support::info(format!("two-way alignment: {} set to {v}", speed.label()));
        self.message = Some(format!(
            "Two-way alignment at {}: {}.",
            speed.label(),
            opendtf_protocol::pass::align_label(v)
        ));
    }

    pub fn align_dismiss(&mut self) {
        self.align_pick = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picking_a_block_sets_that_speeds_value() {
        let mut s = State::new();
        s.prefs.prefs.bidi_adjust = [0, -2, 0];
        s.align_printed(PrintSpeed::Medium, -2);
        let pick = s.align_pick.unwrap();
        assert_eq!(pick.values().len(), 21);
        assert_eq!(pick.values()[0], -12);
        assert_eq!(pick.values()[20], 8);
        s.align_apply();
        assert!(s.align_pick.is_some(), "nothing picked: nothing set");
        s.align_choose(-8);
        s.align_apply();
        assert_eq!(s.prefs.prefs.bidi_adjust[PrintSpeed::Medium as usize], -8);
        assert_eq!(s.align_pick, None);
    }

    #[test]
    fn the_test_job_is_two_passes_at_the_speed_around_the_current_value() {
        let job = crate::print::align_test_job(PrintSpeed::High, 3);
        assert_eq!(job.passes.len(), 2);
        assert_eq!(job.feeds, vec![0, 0], "both halves on one band of film");
        assert_eq!(job.plan.align, Some(PrintSpeed::High));
        assert!(job.plan.nozzle_check, "no cut, never queued");
        assert!(job.plan.printable());
        assert!(job.plan.max_target <= opendtf_protocol::motion::TRAVEL_CEILING);
    }
}
