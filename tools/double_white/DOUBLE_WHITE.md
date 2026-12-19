# White ink volume "double": weave analysis and implementation spec

Source: capture 008 only (USBPcap, printer = device 8). The same layer-A job
(`job-008-A-white-normal.bin`, 5117 × 855 px, 5 channels, Y0 = 144, ink on rows 144..711) was printed
twice: **A** with white volume normal (control op `23 01`), **B** with double (`23 02`, sent at 19:17:50).
No vendor binary was read, and nothing here talked to USB. Every number below comes from a script in
this directory. `python3 verify.py` re-checks all of them (≈50 s; see "Scripts").

---------------------------------------------------------------------------------------------------

## 0. Correction: B is complete

The 13.5 s capture gap (19:19:26.7 → 19:19:40.2) falls **inside a mid-job maintenance stop**
(§3.4). No pass, upload or feed is missing:

* there are 125 arms and 125 EP 0x01 buffers. Arm 111 is at 19:19:11.2 and arm 112 at 19:19:50.4;
* `R 0x4144` (words consumed) equals the running Σ W·360 after **every** pass, across the gap (125/125);
* `R 0x4040` (words received) is 22 851 168 both before the stop and at the resume, so nothing was
  uploaded in the gap;
* every inked pixel of every head row is printed at least once (§2). That would be impossible if a pass were missing.

So all per-pixel counts below cover all rows of B.

---------------------------------------------------------------------------------------------------

## 1. Geometry (Q1)

### 1.1 Base row: proven, 125/125 passes, 19 617 214 dots, 0 off-ink

```
base(n) = Y0 − LEAD + STEP·n + D[n mod 8]          D = [0,4,7,1,3,5,2,6]   (unchanged)
          normal: STEP = 40, LEAD = 1404
          double: STEP = 16, LEAD = 1428            (both: LEAD = 1444 − STEP)
nozzle q of head row r prints image row  y = base(n) + 8q + VOFF[r]
```

* The **interleave table D is unchanged**. Only the per-pass advance changes, from 40 rows (5 nozzles)
  to 16 rows (2 nozzles): 128 rows per 8 passes instead of 320.
* n is the printed-pass index. B has no skipped passes: n = k for k = 0..124, and n even ↔ AWAY (125/125).
* LEAD rule (it fits both modes): pass n = −1 would reach at most row Y0 − 2 (C/Y nozzle 179, VOFF +4),
  so n = 0 is the first pass that can touch Y0. With this LEAD, every row ≥ Y0 is fully covered by
  passes n ≥ 0 (the weights sum check in §2.1 holds for every row).
* **Head rows, VOFF and nozzle ranges are unchanged:** colour q 90..179 and white q 0..89, with VOFF
  K 0, C +4, M 0, Wa −8, Y +4, Wb −4. Decoded B dots: 0 outside these ranges.
* Model-free cross-check (`fit_geometry.py`): for each pass and head row, the script searched every base row that puts all
  of that row's dots on ink, with no weave assumed. The formula value was in the fit set 480/480 times (B)
  and 192/192 (A). It was the unique fit 438 times (B), and 116/125 B passes have at least one head row
  with a unique fit. Wa and Wb always give the same base as the colour rows.

### 1.2 Pass count: proven for this job

Passes n = 0 .. n_end−1, where n_end is the first n with `base(n) − 8 > Y_last` (white q 0, VOFF −8).
A: n_end = 50, B: n_end = 125. Every pass in that range had ink and was printed, and nothing was dropped.
The rule is the same as in normal mode; only `base` changes. Leading or trailing empty passes would be
skipped exactly as in PASS_SPEC §5.

### 1.3 Feed: proven, 124/124 + zero last feed

The PASS_SPEC §5 formula is unchanged and uses this mode's base:

```
R_k    = base(n_k) − base(n_first)           (Y0, LEAD cancel)
FEED_k = 2·(floor(c·R_{k+1}/2) − floor(c·R_k/2)),   c = 286.65·25.4/1440
YTAB   = min(FEED/2, 600),  YDIV = floor(1135807.6·sqrt(2·YTAB))   (124/124)
```

B's 8-pass rhythm (R steps 20 19 10 18 18 13 20 10) gives feeds of 100 96 50 92 90 66 102 50 (±2, because
rounding is cumulative). This is ≈ 647 steps per 8 passes, 0.4 × A, exactly the ratio 16/40.

### 1.4 Fire windows and directions: proven, unchanged

`0x4134 = W = X1 − X0 + 563`, `0x4130 = X0 + 2976` (AWAY) / `X1 + 3550` (HOME-WARD),
`X0 = floor16(min x printed)`, and `R 0x4138 = W − 1`. All hold in 125/125 B passes and 50/50 A passes.
For this 5117-px job the right pad is `E = X1 − min(ceil16(xmax+1), width) = 1` in both modes (a third
data point for PASS_SPEC open question 6: 360 px → 5, 2559 px → 15, 5117 px → 1).

---------------------------------------------------------------------------------------------------

## 2. Coverage (Q2)

### 2.1 Feather weights: generalised ramp, proven

The weight of a covering nozzle is the normal-mode formula with the ramp length 40 replaced by STEP:

```
colour: w(q) = min(q − 89, STEP, 180 − q)        white: w(q) = min(q + 1, STEP, 90 − q)
Σ w over the nozzles covering any row = 91 − STEP     (normal 51, double 75)
```

The sum holds for every row ≥ Y0 in both modes (6 head rows × 2 jobs). In double mode a row is covered
by 5 or 6 passes (B white: 355 rows with 6, 213 rows with 5) instead of 2 or 3.

Measured share of a row's inked pixels printed by covering nozzle q, aggregated over all rows, compared
with the model `m·w(q)/(91−STEP)`: the maximum deviation over all nozzles is ≤ 0.012 in B and ≤ 0.016 in A.

| | colour (K C M Y) | white (Wa, Wb), each |
|---|---|---|
| normal (A) | m = 1: each pixel printed **exactly once** | m = 1: **exactly once** by Wa and once by Wb |
| double (B) | m = 1: each pixel printed **exactly once** | m = 2: each covering pass prints 2w/75 of the pixels |

### 2.2 Exact per-pixel counts (B, every row; the plane-0 bit = value bit 1)

| head row | inked px | printed 1× | 2× | 3× | mean |
|---|---|---|---|---|---|
| K | 146 035 | 146 035 | – | – | 1 |
| C | 318 294 | 318 294 | – | – | 1 |
| M | 478 306 (+5 541 plane 1) | all | – | – | 1 |
| Y | 601 485 (+52 063 plane 1) | all | – | – | 1 |
| Wa | 2 251 732 | 239 426 (10.6 %) | 1 771 515 (78.7 %) | 240 791 (10.7 %) | 2.0006 |
| Wb | 2 251 732 | 240 618 | 1 770 737 | 240 377 | 1.9999 |

(Plane 1, the large-drop bit, uses the same pass choice as plane 0 in all but 153 pixels, and those
153 pixels have value 2, so there is no plane-1 dot to place.) Zero pixels are printed 0 times.

* **The two white prints come from different passes and different nozzles of the same head row.** A pass prints a pixel
  at most once per head row, and the covering nozzles of a row are 16 apart in q. On top of that, **Wa and
  Wb each print independently**: the joint (Wa, Wb) histogram is the product of the marginals, with
  (2,2) = 62 %. The W channel therefore gets on average **4 prints in double vs 2 in normal**: Wa + Wb, each
  doubled. Wa and Wb never print the same row in the same pass (VOFF −8 vs −4 differ by 4 mod 8).
* The vendor's white assignment is **not exactly 2 per head row**: it is 1, 2 or 3 with mean 2. It is a
  fixed mask with period 544 in x (count(x) == count(x+544) in 100 % of the tested pixels, vs 65 % for
  other shifts), like the normal-mode mask. Its construction was not derived and is not needed.
* Colour ink volume and drop sizes are identical in A and B. Colour is spread over 5–6 passes per row
  instead of 2–3 (a finer weave), but each pixel still gets one dot.

---------------------------------------------------------------------------------------------------

## 3. What else changes? (Q3)

| Item | Double vs normal | Evidence |
|---|---|---|
| drop sizes (2-bit values, plane bits) | unchanged: dots are copied from the job values, and only the pass choice differs | 0 off-ink/off-plane dots; colour counts identical |
| head constants 0x4120..27, 0x4150..5B, 0x4128, 0x412C, 0x4160 | unchanged | identical value sets in A and B |
| fire windows 0x4130/0x4134, R4138 | unchanged formulas | 125/125 |
| X print profile (tab 1600, div 16 058 228), 850-count overrun | unchanged | print-move STEPS formula 125/125 (B) and 50/50 (A) |
| Y feed | same formula, smaller R steps | 124/124 |
| pass count | about 2.5× (125 vs 50): same rule, STEP 16 | §1.2 |
| job start/end sequence | unchanged up to the first arm | `sem8.py 19:18:01 19:18:13` |
| **mid-job maintenance stop** | **seen only in B** (see 3.4) | 19:19:11.8 → 19:19:50.4 |

### 3.4 Mid-job maintenance stop (observed; trigger not proven)

This happened after pass 111 of B, 61.7 s after the first arm (A lasted only 27 s from its first arm to its last).
Sequence, abbreviated (`python3 sem8.py 19:19:11.6 19:19:51`):

```
after pass 111 feed:  park home-ward 3940 steps (tab 400, div 45 503 527), then 254 steps (tab 50)   -> pos ~0
400b=c0, 40c0=3a, seek len 3350 (c4/c1/c0)              ; = the end-of-job capping step
401e=02 for 0.33 s (19:19:15.05 -> 15.38)               ; cap pump pulse while capped
40c0=38, full seek home (0x7FFFFFFF)
AWAY 2935 steps (tab 400, div 85 667 973), 400b=c2/40c0=3a/400b=c6,c3,c2, AWAY 3470 steps,
400b=c2/40c0=38/400b=c6,c3,c2, HOME-WARD 6424 steps     ; excursion to ~3400 counts and back (spit/flush? unknown)
[capture gap 19:19:26.7 - 19:19:40.2]                   ; 401e was 02 at 19:19:42.9, so the pump was switched on in the gap
410b=de -> 5e/1e pulses (as at job start), 401e=00
seek 1999 (c4/c1/c0), 401e=02 for 6.0 s (19:19:44.07 -> 50.09), full seek home
re-write head constants, upload the next buffer, arm pass 112 from home (no positioning move;
the print move target already includes the 850 pre-roll: 17 819 steps from count −7)
```

Hypothesis: this is a periodic, time-based flush/maintenance (about 60 s) and not a double-white
feature. Double mode only makes the job long enough to trigger it. That needs a long *normal* job to
confirm. **It is not needed for the weave.** If OpenDTF ever does something similar, it must compute every
move from its own commanded position (PASS_SPEC §4.3) and guarantee `401E=00` on every path
(PASS_SPEC §12). Never replay these lengths.

---------------------------------------------------------------------------------------------------

## 4. Implementation spec (clean room): `WhiteVolume::{Normal, Double}`

Goal: the same geometry and coverage as the vendor, with our own mask. Byte-exactness is not a goal.

### 4.1 Parameters

```rust
pub enum WhiteVolume { Normal, Double }
impl WhiteVolume {
    pub fn step(self) -> i64 { match self { Normal => 40, Double => 16 } }
    pub fn lead(self) -> i64 { 1444 - self.step() }            // 1404 / 1428
    pub fn weight_sum(self) -> u32 { (91 - self.step()) as u32 } // 51 / 75
    pub fn white_prints(self) -> u32 { match self { Normal => 1, Double => 2 } } // per head row (Wa, Wb each)
}
base(n)        = STEP·n + D[n % 8]                     // relative; D unchanged
image_row(n,q) = Y0 − LEAD + base(n) + 8q + VOFF[r]
weight(r,q)    = colour: min(q−89, STEP, 180−q)   white: min(q+1, STEP, 90−q)
```

Do not change VOFF, OFF, the nozzle ranges, the buffer layout, E, the fire windows, the direction
(n even = AWAY) or the X motion. `n_end` keeps its loop (`Y0 − LEAD + base(n) − 8 ≤ Y_last`) with the
mode's base and LEAD.

### 4.2 `covering` (closed form, generalised)

```
t = yrel + LEAD − VOFF[r]
j = DINV[t mod 8]                    // D is still a permutation of 0..7, and STEP is a multiple of 8
s = (t − STEP·j − D[j]) / 8          // = STEP·m + q,   n = 8m + j
for m ≥ 0 with q = s − STEP·m in the head row's nozzle range: Cover{n: 8m+j, q, w: weight(r,q)}
```

There are at most ceil(90/STEP)+1 = 6 covers in double mode (3 in normal), so size the array at 6 or use
a small Vec. Assert Σw == 91 − STEP for every yrel ≥ 0; it holds for both modes by construction.

### 4.3 Colour pixels: one pass each (both modes)

Use the existing `Feather` unchanged, except that `WEIGHT_SUM` becomes `weight_sum()`. Map the lattice
value u ∈ [0,544) to the covering pass whose cumulative-weight interval
`[ceil(544·cum_k/WS), ceil(544·cum_{k+1}/WS))` contains u. Each pass gets its share w/WS, and each pixel is
printed exactly once.

### 4.4 White pixels in double mode: two distinct passes per head row

Wa and Wb are handled independently, with their own phases as now. Use the same intervals as colour (scaled by
WS = 75), and print pixel x in covering pass k iff

```
u ∈ I_k   OR   (u + 272) mod 544 ∈ I_k          // 272 = 544/2
```

Because every white weight is ≤ 16 < 75/2, each interval is shorter than 272. So the two probe points
always fall in **two different passes**, each pixel gets exactly 2 prints per head row (4 W prints in total with
Wa + Wb), and each pass's share is 2w/75, matching the vendor's per-nozzle shares (§2.1). In
`encode_pass` this is a second interval test on the same u. Our scheme is more uniform than the
vendor's 1/2/3 mix (mean 2). That is deliberate and allowed (same mean coverage per nozzle).

Normal mode stays as it is: one print per head row (Wa once, Wb once).

### 4.5 Feed, n_passes, Y0

* `feed_steps_for` takes the mode, because `R_k = base_mode(n_k) − base_mode(n_first)`. Everything else is unchanged.
* Y0 is still the first inked row of the job. Only LEAD changes (1404 → 1428).
* Expect about 2.5× as many passes (and time) per job: 125 vs 50 here.
* The mode must not change anything outside the weave/feed. There is no per-pass register difference.

### 4.6 Tests to add

* For both modes: every inked pixel of a colour row is printed exactly once. White is printed exactly
  `white_prints()` times per head row, in distinct passes. No dot falls outside the nozzle ranges.
* Double mode: per-nozzle share within ±0.02 of `m·w(q)/75` on a solid white block.
* `feed_steps_for(Double, 0..9)` = [100, 96, 50, 92, 90, 66, 102, 50, 102] (B's first 9 feeds; R from 0).
* `base`/`covering` golden values: B pass k has base row Y0 − 1428 + 16k + D[k%8], e.g. −1284, −1264,
  −1245, −1235 for Y0 = 144.

---------------------------------------------------------------------------------------------------

## 5. Proven vs hypothesised

| Claim | Status |
|---|---|
| B captured completely (125 passes); gap inside maintenance stop | proven: R4144 continuity 125/125, R4040 unchanged, zero 0-count pixels |
| base(n) = Y0 − 1428 + 16n + D[n%8] in double | proven: 125/125 passes, 19.6 M dots, 0 off-ink; model-free fit agrees 480/480 |
| nozzle ranges, VOFF, OFF, buffer layout unchanged | proven (same decode, 0 violations) |
| LEAD = 1444 − STEP as a general rule | fits both modes (2 data points); the meaning "pass −1 ends at Y0 − 2" is an interpretation |
| feed formula with the mode's base; YTAB/YDIV | proven, 124/124 |
| fire windows, directions, R4138, print-move STEPS, head constants | proven unchanged (125/125, constants identical) |
| weights `min(…, STEP, …)`, Σ = 91 − STEP | proven: every row, both modes; shares within 0.016 |
| colour printed exactly once in double | proven (all 1.54 M colour pixels) |
| white printed 1–3× per head row (mean 2.000), Wa and Wb independent, the two prints in different passes and nozzles | proven (counts in §2.2) |
| vendor white mask construction (why 1/3 instead of 2) | not derived (period 544 measured) |
| mid-job maintenance is time-based (~60 s) and not caused by double mode | hypothesis: needs a long normal-mode job |
| E = 1 for width 5117 | measured (A and B), rule still unknown |

## Scripts

All scripts are pure Python with no dependencies. Parsed ops are cached in `$OPENDTF_CACHE` (default: a scratch dir).

| File | Purpose |
|---|---|
| `cap008.py` | capture-008 parser (device 8, both pcaps), job windows, pass-buffer reassembly |
| `sem8.py` | semantic timeline (reuses `pass_analysis/sem.py`): `python3 sem8.py 19:19:11 19:19:51` |
| `passtab.py` | per-arm register table (dir, 0x4130/4134, move, feed, R4138, R4144, POS) |
| `decode.py` | fast pass-buffer decoder/placer (same layout as `raster_model.decode_bits/_place`) |
| `geometry.py` | the model: `base(mode, n, Y0)`, `covering(mode, r, yrel)` |
| `fit_geometry.py` | model-free per-pass, per-head-row base-row search (writes `fit-A/B.json` to the scratch dir) |
| `coverage.py` | per-pixel print counts per head row/plane |
| `shares.py` | per-nozzle share of each row's pixels |
| `verify.py` | **checks every claim above for A and B** and ends with `ALL OK` |
