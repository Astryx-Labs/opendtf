# The built-in M1630 color profiles

Three models, chosen by the printer profile's `[color] builtin(s)` and the print mode: the M1630
Pro's for 720 × 1440 (sections 1–5), the original M1630's (section 6) and the Pro's for 720 × 1080
(section 7). All run the same code (`builtin_m1630::Model`). A model printed at a mode it wasn't made
for has its ink scaled to that mode's rows (the original's 1080 model at 1440: × 0.75).

Question: can OpenDTF print accurate color with no printer profile package (`.pmm`) and no ISO Coated
v2 file, so color works out of the box?

Answer: **yes, closely.** `opendtf_rip::builtin_m1630` is a compact model fitted to the route the
owner confirmed matches the artwork on the printer (2026-12-19): sRGB → ISO Coated v2 (ECI),
Perceptual → the package's device link → its calibration curves → its 180 % total ink limit, at a
100 % ink cap. Against that route, measured through the printer's own profile, it is on average about
**1 ΔE2000** away (table below). The app uses it whenever no package is loaded. OpenDTF never looks for
or loads a package on its own (since 1.11.0); one the user loads under Color → Printer → Load… is
used exactly as before.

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
   `LATTICE` exactly. The example's `fit` mode is the same fit in Rust (no numpy).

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

## 6. The original M1630

`opendtf_rip::builtin_m1630_original`, used when the printer model is the original M1630
(`profiles/lancelot-m1630.toml`: `[color] builtin = "m1630-original"`). The Pro keeps its own model,
byte for byte (test `the_pro_separates_exactly_as_before`).

### The route it copies

A working original M1630 prints from Colorbox with: RGB profile sRGB IEC61966-2.1, CMYK profile
Coated FOGRA39, equipment profile **v720x1080-DTF-4C**, Perceptual, maximum ink 100 % on every
channel. RGB art goes straight from sRGB to the equipment profile (the CMYK profile only matters for
CMYK art), so the route is: **sRGB → equipment profile (Perceptual, no black point compensation) →
raw K C M Y at a 100 % cap.**

The equipment profile, inspected (a user's own file; never committed):

* ICC v4.3 output profile (`prtr`), CMYK data, Lab connection space, made by MainTop (creator and
  CMM `MTCM`), 2025-05-13. Media white L\* ≈ 92, black point Y ≈ 2.8 %.
* A2B0/1/2: `mAB` with a 17 × 17 × 17 × 17 table, identity curves.
* B2A0 (Perceptual): `mBA` with a 25³ table and 4 096-entry input curves; B2A1/B2A2 have identity
  curves. No matrix stage, no separate output curves, so no per-ink curves or density table.
* A private `MTEC` tag (MainTop's editor): three CMYK replacement points with a blend percent
  (CMY 100 → 53/60/65/69, K 100 → K 100, C 100 → 83/1/7/0). Their effect is already in the tables
  the route samples; OpenDTF reads nothing from the tag.
* **Limits implied by B2A0:** over 5 169 + 2 453 samples the largest total ink is **250 %** and the
  largest K **0.90**. The model clips to exactly those (`TOTAL_LIMIT` 2.5, K 0.9). Colorbox's own
  "Maximum ink" was 100 % per channel, so no other limit applies.

Colorbox's density sliders (K 0.30, C 0.10, M 0.40, Y 0.10 on that printer) aren't in the profile and
their meaning isn't known, so the model leaves them out.

### Model

The Pro's shape (5³ lattice, inks to the power 0.8, power 1.25 back, white pinned) with different
knots, chosen by the check grid:

| Knots | Mean | p95 | Max | Dark warm tones (mean / max) |
|---|---|---|---|---|
| 0/.2/.4/.65/1 (the Pro's) | 1.01 | 2.51 | 4.87 | 1.72 / 3.49 |
| 0/.25/.5/.75/1 | 0.89 | 2.04 | 4.93 | – |
| 0/.2/.45/.7/1 | 0.86 | 2.11 | 4.46 | 3.19 / 4.48 |
| **0/.3/.55/.8/1** | **0.85** | **2.02** | **4.31** | **1.88 / 3.31** |

This profile bends most in the mid tones and highlights, so the knots sit higher than the Pro's.

### Accuracy (live test `builtin_m1630_original::close_to_the_equipment_route`)

Lab of both separations through the equipment profile (relative colorimetric), ΔE2000:

| Set | n | Mean | p95 | Max |
|---|---|---|---|---|
| Check grid (13 levels per axis, not fitted on) | 2 197 | 0.87 | 2.09 | 4.31 |
| Grays (every 5 levels) | 52 | 0.71 | 1.50 | 1.64 |
| Skin tones | 6 | 1.05 | 1.74 | 1.74 |
| Primaries and secondaries | 6 | 0.36 | 0.62 | 0.62 |
| Saturated mixes | 6 | 0.38 | 0.94 | 0.94 |
| Dark warm tones | 6 | 1.88 | 3.31 | 3.31 |

The test asserts mean < 1.2 and p95 < 2.5 on the check grid and mean < 1.2 on grays. As for the Pro,
these are model differences, not printed measurements.

### Inks against the Pro

| Color | Equipment route (K C M Y) | Original model | Pro model |
|---|---|---|---|
| Cyan | 0 / 0.42 / 0.01 / 0.15 | 0 / 0.42 / 0.01 / 0.15 | 0 / 0.12 / 0 / 0.07 |
| Magenta | 0 / 0.11 / 0.75 / 0.02 | 0 / 0.10 / 0.76 / 0.02 | 0 / 0.07 / 0.31 / 0 |
| Yellow | 0 / 0.01 / 0 / 0.94 | 0 / 0.01 / 0 / 0.93 | 0 / 0.01 / 0.01 / 0.43 |
| Black | 0.90 / 0.28 / 0.50 / 0.57 | 0.90 / 0.40 / 0.38 / 0.51 | 0.23 / 0.25 / 0.15 / 0.21 |
| Red | 0 / 0 / 0.95 / 0.88 | 0 / 0 / 0.98 / 0.94 | 0 / 0.01 / 0.65 / 0.26 |
| Blue | 0 / 0.92 / 0.46 / 0 | 0 / 0.94 / 0.46 / 0 | 0 / 0.29 / 0.21 / 0.02 |
| Mid gray (128) | 0.10 / 0.43 / 0.35 / 0.35 | 0.10 / 0.43 / 0.35 / 0.36 | 0.05 / 0.08 / 0.07 / 0.08 |

The original's profile lays down two to four times the Pro package's ink: its secondaries run near
full strength and its grays are mostly C, M and Y. That is the equipment profile's own behavior,
which the model reproduces. A Wellprint print on that printer measured about 0.25 C in mixed areas,
between the two; a test print is the real check.

### Limits

* No per-ink curves and no density settings: the profile has none, and Colorbox's density sliders
  aren't understood yet.
* Fitted to one printer's profile (v720x1080-DTF-4C, 720 × 1080 dpi DTF film, 4 colors). Other inks
  or films may differ; load their own profile.
* The other limits of section 5 apply (sources treated as sRGB, no soft proof without a profile).

### Reproduce

```
OPENDTF_EQUIPMENT=…/v720x1080-DTF-4C_mt.icm cargo run --release -p opendtf-rip --example builtin_color_sample -- sample train.csv 17
… -- sample check.csv 13
OPENDTF_FIT_KNOTS=0,0.3,0.55,0.8,1 OPENDTF_FIT_LIMIT=2.5 OPENDTF_FIT_KMAX=0.9 … -- fit train.csv check.csv > lattice.txt
… -- report
```

### 2026-12-27: refitted with the Pro's 720 × 1080 calibration

Owner decision: the route is now **sRGB → equipment profile (Perceptual) → the M1630 Pro's ML
720×1080 calibration curves for K C M Y → its 200 % total ink limit**, made for 720 × 1080. The
equipment profile describes this printer's inks; the Pro's curves are measured (Ben's Colorbox
Adjust curves, digitized from screenshots, agree within about 0.05 and are kept only as a comment in
the profile). The white layer has no curve (that package's White curve duplicates Black and isn't
used). After the curves no color takes more than about 177 % ink or 0.6 K, so the model clips at
200 % and K 0.6. Same knots. Check grid: mean ΔE2000 0.78, p95 1.8, max 4.0. Sample with
`OPENDTF_EQUIPMENT` plus `OPENDTF_CAL_PMM` (the ML720x1080 package).

## 7. The M1630 Pro at 720 × 1080

`opendtf_rip::builtin_m1630_pro1080`, fitted exactly like section 3 to the Pro's ML 720×1080 package
(sRGB → ISO Coated v2, Perceptual → its device link → its curves → its 200 % limit). Largest K 0.731.
Pro knots. Check grid: mean ΔE2000 1.21, p95 2.57, max 4.84.

## 8. The M1630 Pro at 720 × 1080 with three drop sizes

`opendtf_rip::builtin_m1630_pro_sml1080`, fitted like section 7 to the Pro's SML 720×1080 package
(the 2.5 pl drop added; its curves and 210 % limit). Largest K 0.56. Pro knots. Check grid: mean
ΔE2000 1.21, p95 2.66, max 4.90.
