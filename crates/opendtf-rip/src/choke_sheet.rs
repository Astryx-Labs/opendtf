//! The white choke test: a strip of nine identical blocks, each printed with
//! a different white inflation (choke inside the color edge, or spread
//! outside it), to find the value that leaves no white halo and no dark rim
//! once pressed on a dark shirt.
//!
//! This module only draws: one block (a red circle, a blue box and a thin
//! yellow line on transparent film) and the white labels. The app prints the
//! nine blocks as separate items, each with its own inflation, through the
//! normal white pipeline, so the test uses the sheet's real white settings.
//!
//! Everything is drawn from geometry (no image files).

use image::RgbaImage;

use crate::lpi_sheet::{text_rects, text_width};

/// The inflation of each block, left to right, in 720 dpi pixels (negative:
/// choke, positive: spread).
pub const VALUES: [i32; 9] = [-12, -9, -6, -3, 0, 3, 6, 9, 12];
/// One block, inches.
pub const BLOCK_W_IN: f32 = 1.1;
pub const BLOCK_H_IN: f32 = 0.9;
/// Space between blocks, inches.
pub const GAP_IN: f32 = 0.1;
/// The label rows above (title) and below (values) the blocks, inches.
pub const LABEL_H_IN: f32 = 0.25;
/// Space between a label row and the blocks, inches.
pub const LABEL_GAP_IN: f32 = 0.1;
/// The whole strip, inches.
pub const WIDTH_IN: f32 = VALUES.len() as f32 * BLOCK_W_IN + (VALUES.len() - 1) as f32 * GAP_IN;
pub const HEIGHT_IN: f32 = 2.0 * (LABEL_H_IN + LABEL_GAP_IN) + BLOCK_H_IN;
/// Capital height of the labels, inches.
const CAP: f32 = 0.12;

const RED: [u8; 4] = [226, 52, 43, 255];
const BLUE: [u8; 4] = [47, 111, 224, 255];
const YELLOW: [u8; 4] = [242, 194, 48, 255];
/// Labels print in white ink alone, so they read on a dark shirt.
const WHITE: [u8; 4] = [255, 255, 255, 255];

/// A block's short label: "C12" (choke), "0", "S12" (spread).
pub fn label(v: i32) -> String {
    match v {
        0 => "0".to_string(),
        v if v < 0 => format!("C{}", -v),
        v => format!("S{v}"),
    }
}

/// A block's left edge on the strip, inches.
pub fn block_x(i: usize) -> f32 {
    i as f32 * (BLOCK_W_IN + GAP_IN)
}

/// The blocks' top edge on the strip, inches.
pub fn block_y() -> f32 {
    LABEL_H_IN + LABEL_GAP_IN
}

/// The value labels' top edge on the strip, inches.
pub fn values_y() -> f32 {
    block_y() + BLOCK_H_IN + LABEL_GAP_IN
}

fn size(w_in: f32, h_in: f32, dx: f32, dy: f32) -> (u32, u32) {
    (
        (w_in * dx).round().max(1.0) as u32,
        (h_in * dy).round().max(1.0) as u32,
    )
}

/// One block at `dpi_x` × `dpi_y`: a red circle, a blue box and a thin
/// yellow line, so a halo or a rim shows on a curve, on corners and on a
/// fine line.
pub fn block(dpi_x: f32, dpi_y: f32) -> RgbaImage {
    let (dx, dy) = (dpi_x.max(1.0), dpi_y.max(1.0));
    let (w, h) = size(BLOCK_W_IN, BLOCK_H_IN, dx, dy);
    let mut img = RgbaImage::new(w, h);
    // Circle: center (0.3, 0.4), radius 0.26 in.
    let (cx, cy, r) = (0.3f32, 0.4f32, 0.26f32);
    // Box: 0.62..1.0 across, 0.12..0.68 down.
    let bx = [0.62f32, 0.12, 1.0, 0.68];
    // Line: 0.08..1.02 across, 0.02 in thick at 0.8 down.
    let ln = [0.08f32, 0.79, 1.02, 0.81];
    for (x, y, p) in img.enumerate_pixels_mut() {
        let xi = (x as f32 + 0.5) / dx;
        let yi = (y as f32 + 0.5) / dy;
        let inside = |b: [f32; 4]| xi >= b[0] && xi < b[2] && yi >= b[1] && yi < b[3];
        if (xi - cx).powi(2) + (yi - cy).powi(2) <= r * r {
            p.0 = RED;
        } else if inside(bx) {
            p.0 = BLUE;
        } else if inside(ln) {
            p.0 = YELLOW;
        }
    }
    img
}

fn draw_text(img: &mut RgbaImage, s: &str, x: f32, y: f32, dx: f32, dy: f32) {
    let (w, h) = (img.width(), img.height());
    for r in text_rects(s, x, y, CAP) {
        let x0 = (r[0] * dx).round().clamp(0.0, w as f32) as u32;
        let y0 = (r[1] * dy).round().clamp(0.0, h as f32) as u32;
        let x1 = ((r[0] + r[2]) * dx).round().clamp(0.0, w as f32) as u32;
        let y1 = ((r[1] + r[3]) * dy).round().clamp(0.0, h as f32) as u32;
        for yy in y0..y1 {
            for xx in x0..x1 {
                img.put_pixel(xx, yy, image::Rgba(WHITE));
            }
        }
    }
}

/// The title row (across the strip): which test, and the value the sheet
/// had when it printed.
pub fn title(current: i32, dpi_x: f32, dpi_y: f32) -> RgbaImage {
    let (dx, dy) = (dpi_x.max(1.0), dpi_y.max(1.0));
    let (w, h) = size(WIDTH_IN, LABEL_H_IN, dx, dy);
    let mut img = RgbaImage::new(w, h);
    let s = format!("OPENDTF WHITE CHOKE TEST   NOW {}", label(current));
    draw_text(&mut img, &s, 0.0, (LABEL_H_IN - CAP) / 2.0, dx, dy);
    let hint = "PICK THE CLEANEST EDGE";
    draw_text(
        &mut img,
        hint,
        WIDTH_IN - text_width(hint, CAP),
        (LABEL_H_IN - CAP) / 2.0,
        dx,
        dy,
    );
    img
}

/// The value row (across the strip): each block's label centered under it.
pub fn values(dpi_x: f32, dpi_y: f32) -> RgbaImage {
    let (dx, dy) = (dpi_x.max(1.0), dpi_y.max(1.0));
    let (w, h) = size(WIDTH_IN, LABEL_H_IN, dx, dy);
    let mut img = RgbaImage::new(w, h);
    for (i, &v) in VALUES.iter().enumerate() {
        let s = label(v);
        let x = block_x(i) + (BLOCK_W_IN - text_width(&s, CAP)) / 2.0;
        draw_text(&mut img, &s, x, (LABEL_H_IN - CAP) / 2.0, dx, dy);
    }
    img
}

/// The whole strip as one picture (dialogs, the guide): the title, the
/// blocks and the values. The print path places the parts separately.
pub fn preview(current: i32, dpi: f32) -> RgbaImage {
    let (w, h) = size(WIDTH_IN, HEIGHT_IN, dpi, dpi);
    let mut img = RgbaImage::new(w, h);
    let put = |img: &mut RgbaImage, part: &RgbaImage, x_in: f32, y_in: f32| {
        image::imageops::overlay(
            img,
            part,
            (x_in * dpi).round() as i64,
            (y_in * dpi).round() as i64,
        );
    };
    put(&mut img, &title(current, dpi, dpi), 0.0, 0.0);
    let b = block(dpi, dpi);
    for i in 0..VALUES.len() {
        put(&mut img, &b, block_x(i), block_y());
    }
    put(&mut img, &values(dpi, dpi), 0.0, values_y());
    img
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nine_blocks_from_choke_12_to_spread_12_fit_eleven_inches() {
        assert_eq!(VALUES.len(), 9);
        assert_eq!(VALUES[0], -12);
        assert_eq!(VALUES[4], 0);
        assert_eq!(VALUES[8], 12);
        const { assert!(WIDTH_IN <= 11.0) };
        // About 40 mm of film.
        let mm = HEIGHT_IN * 25.4;
        assert!((38.0..=44.0).contains(&mm), "{mm}");
        assert_eq!(label(-3), "C3");
        assert_eq!(label(0), "0");
        assert_eq!(label(6), "S6");
    }

    #[test]
    fn a_block_has_red_blue_and_a_thin_yellow_line() {
        let b = block(720.0, 720.0);
        assert_eq!((b.width(), b.height()), (792, 648));
        let at = |x: f32, y: f32| b.get_pixel((x * 720.0) as u32, (y * 720.0) as u32).0;
        assert_eq!(at(0.3, 0.4), RED);
        assert_eq!(at(0.8, 0.4), BLUE);
        assert_eq!(at(0.5, 0.8), YELLOW);
        assert_eq!(at(0.5, 0.05)[3], 0, "film shows around the shapes");
    }

    #[test]
    fn labels_are_white_ink_only() {
        let v = values(720.0, 720.0);
        let mut seen = 0;
        for p in v.pixels() {
            if p.0[3] > 0 {
                assert_eq!(p.0, WHITE);
                seen += 1;
            }
        }
        assert!(seen > 100, "labels drawn");
        let t = title(-3, 100.0, 100.0);
        assert!(t.pixels().any(|p| p.0[3] > 0));
    }

    #[test]
    fn the_preview_holds_all_parts() {
        let p = preview(0, 50.0);
        assert_eq!(p.width(), (WIDTH_IN * 50.0).round() as u32);
        let red = p.pixels().filter(|q| q.0 == RED).count();
        assert!(red > 9 * 200, "{red}");
    }
}
