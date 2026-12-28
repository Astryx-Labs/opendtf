//! Sampling and fitting tool for the built-in M1630 color models
//! (tools/color/BUILTIN_PROFILE.md). Reads the owner's own files at run time;
//! nothing from them is written into the repo, only the fitted numbers.
//!
//! The printer is either a package (`OPENDTF_PMM`, the M1630 Pro's) or an
//! equipment profile (`OPENDTF_EQUIPMENT`, an ICC/ICM such as the original
//! M1630's Colorbox profile):
//!
//!   … -- sample out.csv [steps]   r g b K C M Y L a b through the route
//!   … -- lab in.csv out.csv       K C M Y per line → L a b on the printer
//!   … -- fit train.csv check.csv  the lattice (stdout) and ΔE2000 (stderr)
//!   … -- report                   the built-in model against the route
//!   … -- curves                   the package's curves (packages only)
//!
//! With `OPENDTF_CAL_PMM` the equipment route continues through that
//! package's calibration curves, clips and total ink limit.
//!
//! Routes: with a package, sRGB → reference (`OPENDTF_REFERENCE`),
//! Perceptual → its device link → calibration → its ink limit. With an
//! equipment profile, sRGB → that profile, Perceptual, straight to K C M Y
//! at a 100 % cap per ink (Colorbox's "Maximum ink 100 %"); the profile's
//! own B2A table carries whatever total-ink limit it was built with.
//!
//! `fit` is the same fit as tools/color/builtin_fit/fit.py (5 × 5 × 5
//! tetrahedral lattice, nodes at KNOTS, each ink fitted to the power 0.8,
//! least squares, white pinned to zero), in Rust so it needs no numpy.
//! `OPENDTF_FIT_LIMIT` and `OPENDTF_FIT_KMAX` set the model's total-ink
//! limit and K clip (defaults 1.8 and 0.847, the Pro's); `OPENDTF_FIT_KNOTS`
//! its knots.
use std::io::Write;
use std::sync::Arc;

use opendtf_rip::color::{
    ColorChain, ColorOptions, IccProfile, Intent, PrinterProfile, ReferenceProfile, SourceProfile,
    ink_to_lab,
};

/// The lattice's sRGB knots: `OPENDTF_FIT_KNOTS="0,0.2,0.4,0.65,1"` (the default).
fn knots() -> [f64; 5] {
    std::env::var("OPENDTF_FIT_KNOTS")
        .ok()
        .and_then(|v| {
            let k: Vec<f64> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
            k.try_into().ok()
        })
        .unwrap_or([0.0, 0.2, 0.4, 0.65, 1.0])
}
const N: usize = 5;
const POWER: f64 = 0.8;

fn printer() -> (Arc<PrinterProfile>, bool) {
    if let Ok(e) = std::env::var("OPENDTF_EQUIPMENT") {
        let icc = IccProfile::load(e.as_ref()).expect("equipment profile");
        // `OPENDTF_CAL_PMM`: a package whose calibration (curves, clips,
        // total ink limit) follows the equipment profile (the original
        // M1630's route uses the Pro's ML720x1080 calibration).
        let cal = std::env::var("OPENDTF_CAL_PMM").ok().map(|p| {
            PrinterProfile::load(p.as_ref())
                .expect("calibration package")
                .calibration
                .expect("a calibration in the package")
        });
        (
            Arc::new(PrinterProfile::from_parts(icc, cal).expect("a CMYK printer profile")),
            true,
        )
    } else {
        let pmm = std::env::var("OPENDTF_PMM").expect("OPENDTF_PMM or OPENDTF_EQUIPMENT");
        (
            Arc::new(PrinterProfile::load(pmm.as_ref()).expect("printer package")),
            false,
        )
    }
}

fn route(printer: &Arc<PrinterProfile>, equipment: bool) -> ColorOptions {
    let mut o = ColorOptions::new(printer.clone());
    o.source = SourceProfile::Srgb;
    if equipment {
        // Straight through the equipment profile's perceptual table.
        o.chain = ColorChain::Direct;
        o.intent = Intent::Perceptual;
        o.black_point_compensation = false;
    } else {
        let refp = std::env::var("OPENDTF_REFERENCE").expect("OPENDTF_REFERENCE");
        o.chain = ColorChain::Reference {
            profile: ReferenceProfile::load(refp.as_ref()).expect("reference"),
            variant: Intent::Perceptual,
        };
    }
    o
}

fn read_rows(path: &str) -> Vec<Vec<f64>> {
    std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.split_whitespace().map(|x| x.parse().unwrap()).collect())
        .collect()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (printer, equipment) = printer();
    match args.get(1).map(String::as_str) {
        Some("sample") => {
            let o = route(&printer, equipment);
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
            let max_total = inks
                .iter()
                .map(|k| k.iter().sum::<f32>())
                .fold(0.0f32, f32::max);
            let max_k = inks.iter().map(|k| k[0]).fold(0.0f32, f32::max);
            eprintln!(
                "{} samples, package ink limit {:?}, largest total ink {max_total:.3}, largest K {max_k:.3}",
                rgbs.len(),
                o.total_limit()
            );
        }
        Some("lab") => {
            let inks: Vec<[f32; 4]> = read_rows(&args[2])
                .iter()
                .map(|v| [v[0] as f32, v[1] as f32, v[2] as f32, v[3] as f32])
                .collect();
            let labs = ink_to_lab(&printer, &inks).unwrap();
            let mut f = std::io::BufWriter::new(std::fs::File::create(&args[3]).unwrap());
            for l in labs {
                writeln!(f, "{:.4} {:.4} {:.4}", l[0], l[1], l[2]).unwrap();
            }
        }
        Some("fit") => fit(&printer, &args[2], args.get(3).map(String::as_str)),
        Some("report") => report(&printer, equipment),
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
        _ => eprintln!(
            "usage: builtin_color_sample sample OUT [steps] | lab IN OUT | fit TRAIN [CHECK] | report | curves"
        ),
    }
}

// ── the fit (as tools/color/builtin_fit/fit.py) ───────────────────────────

fn limits() -> (f64, f64) {
    let get = |k: &str, d: f64| {
        std::env::var(k)
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(d)
    };
    (
        get("OPENDTF_FIT_LIMIT", 1.8),
        get("OPENDTF_FIT_KMAX", 0.847),
    )
}

/// Tetrahedral weights of one color: (node, weight) for the 4 corners.
fn weights(rgb: [f64; 3]) -> [(usize, f64); 4] {
    let knots = knots();
    let cell = |x: f64| {
        let j = (0..N - 1)
            .rev()
            .find(|&j| x >= knots[j])
            .unwrap_or(0)
            .min(N - 2);
        let f = ((x - knots[j]) / (knots[j + 1] - knots[j])).clamp(0.0, 1.0);
        (j, f)
    };
    let c = rgb.map(cell);
    let f = [c[0].1, c[1].1, c[2].1];
    let mut ord = [0usize, 1, 2];
    ord.sort_by(|&a, &b| f[b].total_cmp(&f[a]));
    let stride = [N * N, N, 1];
    let mut at = (c[0].0 * N + c[1].0) * N + c[2].0;
    let mut out = [(at, 1.0 - f[ord[0]]); 4];
    for k in 0..3 {
        at += stride[ord[k]];
        out[k + 1] = (at, f[ord[k]] - if k < 2 { f[ord[k + 1]] } else { 0.0 });
    }
    out
}

fn model(rgb: [f64; 3], th: &[[f64; 4]], limit: f64, kmax: f64) -> [f32; 4] {
    let mut v = [0.0f64; 4];
    for (n, w) in weights(rgb) {
        for ch in 0..4 {
            v[ch] += w * th[n][ch];
        }
    }
    let max = [kmax, 1.0, 1.0, 1.0];
    let mut p = [0.0f64; 4];
    for ch in 0..4 {
        p[ch] = v[ch].max(0.0).powf(1.0 / POWER).clamp(0.0, max[ch]);
    }
    let t: f64 = p.iter().sum();
    if t > limit {
        p.iter_mut().for_each(|x| *x *= limit / t);
    }
    p.map(|x| x as f32)
}

/// Least squares with the white node pinned: normal equations, Cholesky.
/// One fit sample: its tetrahedral weights and its powered inks.
type Row = ([(usize, f64); 4], [f64; 4]);

fn solve(rows: &[Row]) -> Vec<[f64; 4]> {
    let m = N * N * N - 1; // without white
    let mut ata = vec![0.0f64; m * m];
    let mut atb = vec![[0.0f64; 4]; m];
    for (w, y) in rows {
        for &(i, wi) in w {
            if i == m || wi == 0.0 {
                continue;
            }
            for &(j, wj) in w {
                if j == m {
                    continue;
                }
                ata[i * m + j] += wi * wj;
            }
            for ch in 0..4 {
                atb[i][ch] += wi * y[ch];
            }
        }
    }
    for i in 0..m {
        ata[i * m + i] += 1e-9;
    }
    // Cholesky A = L Lᵀ.
    let mut l = vec![0.0f64; m * m];
    for i in 0..m {
        for j in 0..=i {
            let mut s = ata[i * m + j];
            for k in 0..j {
                s -= l[i * m + k] * l[j * m + k];
            }
            if i == j {
                l[i * m + i] = s.max(1e-12).sqrt();
            } else {
                l[i * m + j] = s / l[j * m + j];
            }
        }
    }
    let mut th = vec![[0.0f64; 4]; m + 1];
    for ch in 0..4 {
        let mut z = vec![0.0f64; m];
        for i in 0..m {
            let mut s = atb[i][ch];
            for k in 0..i {
                s -= l[i * m + k] * z[k];
            }
            z[i] = s / l[i * m + i];
        }
        for i in (0..m).rev() {
            let mut s = z[i];
            for k in i + 1..m {
                s -= l[k * m + i] * th[k][ch];
            }
            th[i][ch] = s / l[i * m + i];
        }
    }
    for r in th.iter_mut() {
        for v in r.iter_mut() {
            *v = (*v * 1e4).round() / 1e4;
        }
    }
    th[m] = [0.0; 4];
    th
}

fn fit(printer: &PrinterProfile, train: &str, check: Option<&str>) {
    let (limit, kmax) = limits();
    let t = read_rows(train);
    let rows: Vec<_> = t
        .iter()
        .map(|v| {
            let rgb = [v[0] / 255.0, v[1] / 255.0, v[2] / 255.0];
            (
                weights(rgb),
                [v[3], v[4], v[5], v[6]].map(|x| x.max(0.0).powf(POWER)),
            )
        })
        .collect();
    let th = solve(&rows);
    for (name, path) in [("fit grid", Some(train)), ("check grid", check)] {
        let Some(path) = path else { continue };
        let d = read_rows(path);
        let inks: Vec<[f32; 4]> = d
            .iter()
            .map(|v| model([v[0] / 255.0, v[1] / 255.0, v[2] / 255.0], &th, limit, kmax))
            .collect();
        let labs = ink_to_lab(printer, &inks).unwrap();
        let de: Vec<f64> = d
            .iter()
            .zip(&labs)
            .map(|(v, l)| de2000([v[7], v[8], v[9]], *l))
            .collect();
        let (mean, p95, max) = stats(de);
        eprintln!("{name}: ΔE00 mean {mean:.2} p95 {p95:.2} max {max:.2}");
    }
    for r in &th {
        println!("    [{:.4}, {:.4}, {:.4}, {:.4}],", r[0], r[1], r[2], r[3]);
    }
}

/// The original M1630's built-in model against the equipment route (or the
/// Pro's against its package route), per set, and pure-ink amounts.
fn report(printer: &Arc<PrinterProfile>, equipment: bool) {
    let o = route(printer, equipment);
    let ours = |c: [u8; 3]| {
        if equipment {
            opendtf_rip::builtin_m1630_original::ink(c)
        } else {
            opendtf_rip::builtin_m1630::ink(c)
        }
    };
    let lv = |i: u32| ((i * 255) as f64 / 12.0).round() as u8;
    let grid: Vec<[u8; 3]> = (0..13)
        .flat_map(|r| (0..13).flat_map(move |g| (0..13).map(move |b| [lv(r), lv(g), lv(b)])))
        .collect();
    let grays: Vec<[u8; 3]> = (0..=255u8).step_by(5).map(|v| [v, v, v]).collect();
    let sets: [(&str, Vec<[u8; 3]>); 6] = [
        ("check grid 13^3", grid),
        ("grays", grays),
        (
            "skin tones",
            vec![
                [255, 224, 196],
                [241, 194, 125],
                [224, 172, 105],
                [198, 134, 66],
                [141, 85, 36],
                [92, 51, 23],
            ],
        ),
        (
            "primaries",
            vec![
                [255, 0, 0],
                [0, 255, 0],
                [0, 0, 255],
                [0, 255, 255],
                [255, 0, 255],
                [255, 255, 0],
            ],
        ),
        (
            "saturated mixes",
            vec![
                [255, 128, 0],
                [128, 0, 255],
                [0, 128, 255],
                [255, 0, 128],
                [128, 255, 0],
                [0, 255, 128],
            ],
        ),
        (
            "dark warm tones",
            vec![
                [96, 64, 0],
                [80, 64, 16],
                [80, 48, 0],
                [64, 48, 16],
                [96, 64, 32],
                [80, 64, 48],
            ],
        ),
    ];
    for (name, cols) in &sets {
        let r: Vec<[f32; 4]> = cols.iter().map(|&c| o.ink_for(c).unwrap()).collect();
        let m: Vec<[f32; 4]> = cols.iter().map(|&c| ours(c)).collect();
        let (lr, lm) = (
            ink_to_lab(printer, &r).unwrap(),
            ink_to_lab(printer, &m).unwrap(),
        );
        let (mean, p95, max) = stats(lr.iter().zip(&lm).map(|(a, b)| de2000(*a, *b)).collect());
        println!(
            "| {name} | {} | {mean:.2} | {p95:.2} | {max:.2} |",
            cols.len()
        );
    }
    for (name, c) in [
        ("cyan", [0, 255, 255]),
        ("magenta", [255, 0, 255]),
        ("yellow", [255, 255, 0]),
        ("black", [0, 0, 0]),
        ("red", [255, 0, 0]),
        ("blue", [0, 0, 255]),
        ("mid gray", [128, 128, 128]),
    ] {
        let r = o.ink_for(c).unwrap();
        let m = ours(c);
        let p = opendtf_rip::builtin_m1630::ink(c);
        let f = |v: [f32; 4]| format!("K {:.2} C {:.2} M {:.2} Y {:.2}", v[0], v[1], v[2], v[3]);
        println!("| {name} | {} | {} | {} |", f(r), f(m), f(p));
    }
}

fn stats(mut d: Vec<f64>) -> (f64, f64, f64) {
    d.sort_by(f64::total_cmp);
    let mean = d.iter().sum::<f64>() / d.len() as f64;
    let p95 = d[((d.len() as f64 * 0.95) as usize).min(d.len() - 1)];
    (mean, p95, d[d.len() - 1])
}

/// CIEDE2000 between two Lab colors.
fn de2000(a: [f64; 3], b: [f64; 3]) -> f64 {
    use std::f64::consts::PI;
    let (l1, a1, b1, l2, a2, b2) = (a[0], a[1], a[2], b[0], b[1], b[2]);
    let cb = (a1.hypot(b1) + a2.hypot(b2)) / 2.0;
    let g = 0.5 * (1.0 - (cb.powi(7) / (cb.powi(7) + 25f64.powi(7))).sqrt());
    let (a1p, a2p) = ((1.0 + g) * a1, (1.0 + g) * a2);
    let (c1p, c2p) = (a1p.hypot(b1), a2p.hypot(b2));
    let hue = |b: f64, a: f64| {
        let h = b.atan2(a).to_degrees();
        if h < 0.0 { h + 360.0 } else { h }
    };
    let (h1p, h2p) = (hue(b1, a1p), hue(b2, a2p));
    let dl = l2 - l1;
    let dc = c2p - c1p;
    let mut dh = h2p - h1p;
    if c1p * c2p == 0.0 {
        dh = 0.0;
    } else if dh > 180.0 {
        dh -= 360.0;
    } else if dh < -180.0 {
        dh += 360.0;
    }
    let dhh = 2.0 * (c1p * c2p).sqrt() * (dh.to_radians() / 2.0).sin();
    let lb = (l1 + l2) / 2.0;
    let cbp = (c1p + c2p) / 2.0;
    let hb = if c1p * c2p == 0.0 {
        h1p + h2p
    } else if (h1p - h2p).abs() > 180.0 {
        if h1p + h2p < 360.0 {
            (h1p + h2p + 360.0) / 2.0
        } else {
            (h1p + h2p - 360.0) / 2.0
        }
    } else {
        (h1p + h2p) / 2.0
    };
    let t = 1.0 - 0.17 * ((hb - 30.0).to_radians()).cos()
        + 0.24 * ((2.0 * hb).to_radians()).cos()
        + 0.32 * ((3.0 * hb + 6.0).to_radians()).cos()
        - 0.20 * ((4.0 * hb - 63.0).to_radians()).cos();
    let dth = 30.0 * (-((hb - 275.0) / 25.0).powi(2)).exp();
    let rc = 2.0 * (cbp.powi(7) / (cbp.powi(7) + 25f64.powi(7))).sqrt();
    let sl = 1.0 + 0.015 * (lb - 50.0).powi(2) / (20.0 + (lb - 50.0).powi(2)).sqrt();
    let sc = 1.0 + 0.045 * cbp;
    let sh = 1.0 + 0.015 * cbp * t;
    let rt = -(2.0 * dth * PI / 180.0).sin() * rc;
    ((dl / sl).powi(2) + (dc / sc).powi(2) + (dhh / sh).powi(2) + rt * (dc / sc) * (dhh / sh))
        .sqrt()
}
