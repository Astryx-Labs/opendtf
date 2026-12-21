//! RIP benchmark: one photo-sized item through `build_job` with the app's
//! settings (fitted M1630 conversion, small + large drops, knockout).
//!
//!   cargo run --release -p opendtf-rip --example ripbench -- [width_in] [height_in]
//!
//! Defaults to a 13 × 10 in photo at 300 ppi. Prints the RIP time and an
//! FNV hash of the job (must not change between optimizations). Measure peak
//! memory with `/usr/bin/time -l` (macOS) or `/usr/bin/time -v` (Linux).
use std::time::Instant;

use image::{Rgba, RgbaImage};
use opendtf_rip::job::{BuiltinColor, CmykDrops, JobOptions, build_job};

fn main() {
    let arg = |i: usize, d: f32| {
        std::env::args()
            .nth(i)
            .map_or(d, |s| s.parse().expect("a number"))
    };
    let (w_in, h_in) = (arg(1, 13.0), arg(2, 10.0));
    let (sw, sh) = ((w_in * 300.0) as u32, (h_in * 300.0) as u32);
    let img = RgbaImage::from_fn(sw, sh, |x, y| {
        let n = ((x.wrapping_mul(2_654_435_761) ^ y.wrapping_mul(40_503)) >> 13) as u8;
        Rgba([
            (x * 255 / sw) as u8 ^ (n & 15),
            (y * 255 / sh) as u8,
            n,
            255,
        ])
    });
    let mut opt = JobOptions {
        width_mm: w_in * 25.4,
        mirror: false,
        dot_max: 0.8,
        cmyk_drops: CmykDrops::SmallLarge,
        builtin_color: BuiltinColor::M1630,
        ..Default::default()
    };
    opt.underbase.black_knockout = 26;
    let t = Instant::now();
    let bytes = build_job(&img, &opt);
    let rip = t.elapsed();
    drop(img);
    let hash = bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &b| {
        (h ^ b as u64).wrapping_mul(0x0100_0000_01b3)
    });
    println!(
        "{w_in}x{h_in} in: build_job {:.2} s, job {} MB, fnv {hash:#018x}",
        rip.as_secs_f64(),
        bytes.len() / 1_000_000
    );
}
