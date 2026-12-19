//! Non-destructive photo edits: the pipeline lives in the RIP crate
//! ([`opendtf_rip::edit`]) so it builds optimized even in the hot-reload
//! profile; this module re-exports it for the app.

pub use opendtf_rip::edit::*;

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};

    #[test]
    fn removed_background_prints_no_ink_and_no_white() {
        let mut img = RgbaImage::from_fn(40, 40, |x, y| {
            if (10..30).contains(&x) && (10..30).contains(&y) {
                Rgba([200, 30, 30, 255])
            } else {
                Rgba([255, 255, 255, 255])
            }
        });
        let s = crate::render::Settings {
            width_mm: 20.0,
            ..Default::default()
        };
        let before = crate::render::render(&img, s.clone()).unwrap();
        remove_bg(&mut img, &RemoveBg::default());
        let after = crate::render::render(&img, s).unwrap();
        // White underbase now only under the red square (a quarter of the area).
        assert!(
            after.coverage[4] < before.coverage[4] * 0.5,
            "{:?}",
            after.coverage
        );
        assert!(after.coverage[4] > 5.0);
    }
}
