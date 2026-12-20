//! Sampling tool for the built-in M1630 color model (tools/color/BUILTIN_PROFILE.md).
//! Reads the owner's own files at run time; nothing from them is written into
//! the repo.
//!
//!   OPENDTF_PMM=…/printer.pmm OPENDTF_REFERENCE=…/ISOcoated_v2_eci.icc \
//!     cargo run --release -p opendtf-rip --example builtin_color_sample -- sample out.csv [steps]
//!   … -- lab in.csv out.csv      (K C M Y per line → L a b on the printer)
//!
//! `sample` writes `r g b K C M Y L a b` for an RGB grid (default 17 steps per
//! axis) plus the gray axis at every 8-bit level, through the reference route
//! (sRGB → reference, Perceptual → the package's device link → calibration →
//! ink limit), and the Lab those inks print.
use std::io::Write;
use std::sync::Arc;

use opendtf_rip::color::{
    ColorChain, ColorOptions, Intent, PrinterProfile, ReferenceProfile, SourceProfile, ink_to_lab,
};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let pmm = std::env::var("OPENDTF_PMM").expect("OPENDTF_PMM");
    let printer = Arc::new(PrinterProfile::load(pmm.as_ref()).expect("printer package"));
    match args.get(1).map(String::as_str) {
        Some("sample") => {
            let refp = std::env::var("OPENDTF_REFERENCE").expect("OPENDTF_REFERENCE");
            let reference = ReferenceProfile::load(refp.as_ref()).expect("reference");
            let mut o = ColorOptions::new(printer.clone());
            o.source = SourceProfile::Srgb;
            o.chain = ColorChain::Reference {
                profile: reference,
                variant: Intent::Perceptual,
            };
            let steps: usize = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(17);
            let mut rgbs = Vec::new();
            let lv = |i: usize| ((i * 255) as f64 / (steps - 1) as f64).round() as u8;
            for r in 0..steps {
                for g in 0..steps {
                    for b in 0..steps {
                        rgbs.push([lv(r), lv(g), lv(b)]);
                    }
                }
            }
            rgbs.extend((0..=255u8).map(|v| [v, v, v]));
            let inks: Vec<[f32; 4]> = rgbs.iter().map(|&c| o.ink_for(c).unwrap()).collect();
            let labs = ink_to_lab(&printer, &inks).unwrap();
            let mut f = std::io::BufWriter::new(std::fs::File::create(&args[2]).unwrap());
            for ((c, k), l) in rgbs.iter().zip(&inks).zip(&labs) {
                writeln!(
                    f,
                    "{} {} {} {:.6} {:.6} {:.6} {:.6} {:.4} {:.4} {:.4}",
                    c[0], c[1], c[2], k[0], k[1], k[2], k[3], l[0], l[1], l[2]
                )
                .unwrap();
            }
            eprintln!(
                "{} samples, total ink limit {:?}",
                rgbs.len(),
                o.total_limit()
            );
        }
        Some("lab") => {
            let inks: Vec<[f32; 4]> = std::fs::read_to_string(&args[2])
                .unwrap()
                .lines()
                .filter(|l| !l.trim().is_empty())
                .map(|l| {
                    let v: Vec<f32> = l.split_whitespace().map(|x| x.parse().unwrap()).collect();
                    [v[0], v[1], v[2], v[3]]
                })
                .collect();
            let labs = ink_to_lab(&printer, &inks).unwrap();
            let mut f = std::io::BufWriter::new(std::fs::File::create(&args[3]).unwrap());
            for l in labs {
                writeln!(f, "{:.4} {:.4} {:.4}", l[0], l[1], l[2]).unwrap();
            }
        }
        Some("curves") => {
            // The package's per-channel curves (K C M Y W) and clips, sampled.
            let cal = printer.calibration.as_ref().expect("calibration");
            for i in 0..=16 {
                let v = i as f32 / 16.0;
                let row: Vec<String> = (0..5)
                    .map(|ch| format!("{:.4}", cal.apply(ch, v)))
                    .collect();
                println!("{v:.4} {}", row.join(" "));
            }
        }
        _ => eprintln!("usage: builtin_color_sample sample OUT [steps] | lab IN OUT | curves"),
    }
}
