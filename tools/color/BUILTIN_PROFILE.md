# The built-in M1630 Pro color profile

Question: can OpenDTF print accurate color with no printer profile package (`.pmm`) and no ISO Coated
v2 file, so color works out of the box?

Answer: **yes, closely.** `opendtf_rip::builtin_m1630` is a compact model fitted to the route the
owner confirmed matches the artwork on the printer (2026-12-19): sRGB → ISO Coated v2 (ECI),
Perceptual → the package's device link → its calibration curves → its 180 % total ink limit, at a
100 % ink cap. Against that route, measured through the printer's own profile, it is on average about
**1 ΔE2000** away (table below). The app uses it whenever no package is loaded; a loaded package is
still used exactly as before.

## 1. Model (OpenDTF's own form)

Per pixel, 8-bit sRGB in, raw inks K C M Y out:

1. Each of R, G, B is placed between the lattice knots at sRGB levels **0, 0.2, 0.4, 0.65, 1**
   (0, 51, 102, 166, 255): denser in the darks, where black generation and the ink limit bend fastest.
2. **Tetrahedral interpolation** in a **5 × 5 × 5 lattice** of the four inks, each stored to the
   power 0.8.
3. The power 1.25 undoes that (so ramps curve like the reference's).
4. Each ink is clipped to its maximum (K 0.847, the package's K clip; C, M, Y 1.0), then the total is
   scaled down to 180 % when above it.

**Parameter count:** 500 lattice numbers (125 nodes × 4 inks) + 5 knots + 2 exponents/limits. The
white node is exactly zero (paper white prints no ink). The package's White curve is the identity, so
the white layer needs nothing.

Sizes tried (mean / 95th percentile / max ΔE2000 on the check grid):

| Model | Numbers | Mean | p95 | Max | Dark warm tones (mean / max) |
|---|---|---|---|---|---|
| Polynomial, degree 4 | 140 | 2.75 | 6.13 | 14.9 | – |
| Lattice 4³, uniform | 256 | 1.59 | 3.33 | 9.98 | 2.03 / 9.98 |
| **Lattice 5³, knots 0/.2/.4/.65/1** | **500** | **1.15** | **2.38** | **4.19** | **0.86 / 3.47** |

Fitting in ink space (least squares, white pinned) beat a Lab-Jacobian-weighted fit: many ink mixes
print the same color, and the weighted fit wandered toward those. The 4³ model met the first target
but browns and dark skin reached ΔE 7–10, which matters for apparel; 5³ fixes that.

## 2. Accuracy (live test `builtin_m1630::close_to_the_reference_route`)

Lab of both separations through the package's printer profile (relative colorimetric), ΔE2000:

| Set | n | Mean | p95 | Max |
|---|---|---|---|---|
| Check grid (13 levels per axis, not fitted on) | 2 197 | 1.18 | 2.41 | 4.19 |
| Grays (every 5 levels) | 52 | 0.91 | 2.08 | 2.10 |
| Skin tones | 6 | 1.23 | 2.83 | 2.83 |
| Primaries and secondaries | 6 | 0.77 | 1.68 | 1.68 |
| Saturated mixes | 6 | 0.90 | 1.44 | 1.44 |
| Dark warm tones | 6 | 1.06 | 1.83 | 1.83 |

The test asserts mean < 1.5 and p95 < 3.0 on the check grid and mean < 1.5 on grays. These are model
differences measured through the printer profile, **not** printed measurements: a test print against
the package route is the real check. **Confirmed on the printer (2026-12-19):** the owner printed
the same design with the built-in profile and with the package loaded; the built-in print looks good.

## 3. How it was made (reproducible)

1. `crates/opendtf-rip/examples/builtin_color_sample.rs` samples the reference route at run time
   from the owner's files (`OPENDTF_PMM`, `OPENDTF_REFERENCE`): a 17-level RGB grid plus every gray
   level (5 169 colors) for fitting, a 13-level grid for checking, and Lab through the printer profile
   (`color::ink_to_lab`).
2. `tools/color/builtin_fit/fit.py` (numpy) fits the lattice and prints the constants; it reproduces
   `LATTICE` exactly.

## 4. Clean room

The model's numbers are **derived functional parameters**, fitted from the owner's own files (their
printer's package and the free ECI reference) on the owner's machine, and stored in OpenDTF's own
format, applied by OpenDTF's own code, like the start-up's waveforms
(`tools/startup/STARTUP.md`). No vendor file, ICC profile, device link, calibration curve table or
sampled data is shipped or committed. The owner decided on this approach for out-of-the-box use
(2026-12-19).

## 5. Limits

* Source images are treated as sRGB (an embedded profile is not converted; load the package for
  that, or convert the art to sRGB).
* No soft proof without a package: the preview shows the artwork's own colors.
* Fitted for the M1630 Pro's DTF film package (F1080-DTF, 720 × 1440). Other inks or films need their
  own package.
* The CLI keeps the old naive conversion by default (`JobOptions::builtin_color = Naive`), so its
  jobs stay byte-identical; the app uses the built-in M1630 profile.
