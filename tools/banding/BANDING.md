# Banding: OpenDTF's feather mask vs the vendor's (analysis only)

Question: a real OpenDTF print (feather Standard = 40-row step, bidirectional, normal white) shows fine,
regular horizontal lines: light hairlines in solid black and a fine stripe texture in flat pink. The film feed
per pass is the vendor's (PASS_SPEC, CAPTURE009), and every pixel is printed exactly once. Does our per-dot pass
assignment (the feather mask) differ from the vendor's in a way that explains visible seams?

Data: capture 009 bursts 3 (Standard, Bi, normal white) and 2 (Fine, normal white), all printing the same
layer-A job (`tap-9100/conn-*.c2s.bin`, 2559 × 855 px, Y0 = 144), plus capture 008 A (normal white, another session, a
5117-px job with the same Y0). Vendor dots are decoded from the EP 0x01 pass buffers with the established
raster layout (`../raster_model.py`, `../double_white/decode.py`). OpenDTF's dots come from **our encoder's pass
buffers** for the identical job bytes and parameters, decoded the same way. Nothing here talked to the printer,
and no vendor binary was read. Claims marked *proven* are re-checked by `verify.py` (**ALL PASS**, about 1 min).

## Answer

| | |
|---|---|
| Same pass count and pass windows? | Yes: 50/50 passes, same n, direction and X0. X1 differs only in the last pass (2495 vs 2511), because a different dot lands at the edge (proven) |
| Same dot, same pass? | **No: 57.98 %, which is exactly the chance level (57.97 %)** of two independent masks with these per-row shares. 42 % of dots go to a different pass. Our assignment is unrelated to the vendor's, dot for dot (proven) |
| Same per-row counts? | Nearly: per-pass share per row differs by 0.010 on average (max 0.046). That is the vendor's own per-row noise; ours is exact to ±1 px per 544 (proven) |
| Same per-nozzle shares (ramp), end-nozzle use, drop sizes? | **Yes**: vendor share(q) = w(q)/51 within 0.010 for every nozzle; end-nozzle share per row class within 0.003 of ours; no drop-size feathering (proven) |
| What differs? | **The micro-structure.** The vendor's mask is a fixed, noise-like 2D dither in pass-local coordinates (column x, nozzle step). Ours (up to main 3453df0) was a 1D golden-ratio lattice per row: strongly tonal, independent from nozzle to nozzle (proven) |
| Banding cause? | **No systematic density or seam difference** that could draw hairlines (proven). The tonal lattice is a plausible cause of a fine, row-dependent texture in tints (**inferred**, not measured on film). The hairlines in solid black are **not explained** by the mask |
| Fix | Branch `fix/weave-mask` (worktree `opendtf-gui`): a 544 × 32 blue-noise tile laid on the pass-local lattice. It reproduces the vendor's statistics in Standard and Fine. It does not reproduce the vendor's per-dot choice, which is a table we cannot derive |

---------------------------------------------------------------------------------------------------

## 1. The vendor's assignment rule (what can be said)

All proven on burst 3 unless noted (`verify.py` §1–3, §5; `compare.py`):

1. **Fixed table, image-independent.** Pass(r, y, x) = M_r[y − Y0][x mod 544]:
   * x and x + 544 share the pass in 1 396 217 of 1 396 217 pairs;
   * capture 008 A (a different day's session and a 5117-px job, also Y0 = 144) agrees with capture 009 on
     **5 733 742 of 5 733 742** shared (head row, y, x mod 544) keys.

   Y0 was 144 in both, so "y − Y0" (not absolute y) rests on capture 005 (raster_model). The colour dots of
   bursts 1 and 2 are identical, so the table depends only on STEP (CAPTURE009 §1.1).
2. **Shares: the linear ramp exactly.** Per-nozzle mean share = w(q)/51 within 0.0103 (white) and 0.0066 (colour), with
   no systematic shape. The ramp length equals STEP, as CAPTURE009 found.
3. **Per-row counts are not exact.** A row whose minority nozzle has weight 14/51 (149 of 544 expected) got 140, and
   one with 13/51 (139 expected) got 152. So it is a threshold/dither table, not a quota per row.
4. **No drop-size feathering.** Every large pixel (2 281 619) gets its plane-1 bit, always in the same pass as
   its plane-0 dot; drop size follows the image only, for every nozzle position. The same holds for burst 2.
5. **No column-parity or direction rule.** Share of the first covering pass at even/odd x: 0.403/0.400 (AWAY rows),
   0.404/0.403 (HOME-WARD rows); flat over x mod 2, 4, 8, 16. (All passes covering a row share n's parity, so a
   row is never split between directions in the first place.)
6. **Per head row, independent.** Correlation of the pass choice between any two head rows at the same pixel:
   |r| ≤ 0.008. Each head row (K, C, M, Y, Wa, Wb) has its own partition.
7. **2D blue-noise in the pass lattice.** Rows y and y + 8 are printed by the same passes with adjacent nozzles.
   In that lattice the choice is isotropic and dispersed: the correlation of n is −0.41 for the next column and −0.41
   for the next nozzle, and +0.19 at lag 2 in both directions. Rows of other row classes (y + 1 … y + 7, always
   other passes) are uncorrelated (|r| ≤ 0.002). Along a row the pattern is noise-like: the strongest spectral
   line (period ≥ 4 px) carries 1.1 % of the variance (white noise ≈ 1.2 %). A minority pass almost never fires
   adjacent nozzles at the same column (e.g. pass 23 at q76 and q77: 0 shared columns).

Not derivable from the data (**open**): the generator of M. It is not a 1D lattice (no multiplier makes any
row's first-pass set an arc). Rows with the same covering nozzles 320 rows apart (passes n + 8) agree at chance
(0.58), and no x shift makes them equal (best 387 of 544 columns). No y-period in {64, 128, 136, 256, 272, 512, 544} is consistent with a shared threshold
matrix. The table is known only for y − Y0 = 0..567 (every capture so far used Y0 = 144 and ≤ 568 inked rows).
**Closest exact model:** the learned table (`raster_model.Mask`), 100 % inside the captured rows and undefined
outside them. **Closest rule:** the blue-noise tile below, 57.9 % per dot (chance) but with the vendor's statistics.

## 2. Our assignment vs the vendor's (burst 3, Standard)

`compare.py --ours old` (old = the lattice mask; the Python port in `dots.py` gives the same 3 025 435 dots as
the Rust encoder at 3453df0) and `--ours new` (branch):

| Statistic (white rows unless noted) | Vendor | Old lattice | New tile |
|---|---|---|---|
| per-dot agreement with the vendor (chance 0.5797) | – | 0.5798 | 0.5793 |
| P(same pass), next column (0,1) | 0.410 | 0.399 | 0.406 |
| P(same pass), 2 / 3 / 4 columns | 0.650 / 0.544 / 0.607 | 0.536 / **0.704** / **0.364** | 0.613 / 0.579 / 0.575 |
| P(same pass), next nozzle of the same passes (dy 8) | 0.409 | **0.586** (independent) | 0.407 |
| corr(n), dx 1 / dx 2 | −0.409 / +0.190 | −0.373 / −0.081 | −0.402 / +0.070 |
| corr(n), dy 8 / dy 16 | −0.408 / +0.192 | −0.015 / +0.046 | −0.404 / +0.081 |
| corr(n), dy 1…7 (other row classes) | ≤ 0.002 | up to 0.048 | ≤ 0.007 |
| tonal strength (strongest line, period ≥ 4 px) | 0.011 | **0.163** | 0.012 |
| per-row per-pass share vs vendor, mean / max | – | 0.010 / 0.046 | 0.010 / 0.048 |
| end-nozzle (10 outermost) share per row class, max diff | – | 0.003 | 0.003 |

Fine (burst 2 vs our Fine encode, new tile): corr(n) dx 1 −0.560 vs −0.538, dy 8 −0.559 vs −0.543,
tonal 0.017 vs 0.017, agreement 0.198 at chance 0.200. All 125 pass numbers match; 6 passes differ in X0
because a different dot lands at the edge.

The old lattice's pattern depends on the row's shares. Its 4-column statistic swings from 0.05 (balanced rows)
to 0.57 (80/20 rows), while its 3-column one sits at 0.72. Shares cycle with the 40-row feather period, so the
texture's spatial frequency changes from row to row.

## 3. Systematic gaps near the seams? (proven: none)

On the solid white patches (every pixel inked), per row and per pass:

* every pixel is printed exactly once by both drivers, and both drivers give the same per-pass counts within the
  vendor's own row noise;
* each row class (y − Y0 mod 40) takes the same fraction of its dots from the 10 outermost nozzles at either
  end of the range (0.041–0.062) in both drivers: the max difference is 0.003;
* the per-nozzle ramp is the same linear w(q)/51, with no extra taper at the head ends;
* no nozzle position gets smaller or fewer drops.

So no row near a seam gets fewer dots, or more end-nozzle dots, from OpenDTF than from the vendor. **A density
seam (hairline) cannot come from the mask's shares.**

## 4. What can still explain the print (inferred)

* **Fine stripe texture in tints (likely the mask).** The old lattice gave each pass a quasi-periodic comb along
  the row (periods around 2.6, 4.2 and 7 px). Its strength and frequency change with the row's pass shares, i.e.
  with y mod 40. Any small systematic offset between the dots of the two passes sharing a row (carriage
  repeatability, the nozzle-to-nozzle drop velocity of q vs q − 40) or a halftone in the image turns that comb
  into a visible beat that differs from row to row: a fine horizontal stripe texture. The vendor's noise-like
  mask turns the same errors into grain. Fine has 5–6 passes per row and a 16-row cycle, which would also look
  smoother. Consistent with the observation, but not measured on film.
* **Hairlines in solid black (probably not the mask).** The mask gives every row the vendor's coverage and
  nozzle mix. Regular light lines in a full-coverage area point at the vertical dot placement instead: the
  real film advance per pass (the step counts are the vendor's, but film slip, vacuum and roller state are
  physical), or misdirected end nozzles. The vendor would show the same lines under the same conditions.
  Not testable from USB data.

## 5. The change (branch `fix/weave-mask`, worktree `opendtf-gui`)

`crates/opendtf-protocol/src/weave.rs`, `Feather`:

* threshold u ∈ 0..544 from a **544 × 32 blue-noise tile** (void-and-cluster, Gaussian σ = 0.7 with integer
  energies so the tile is identical on every platform, built once at first use, about 50 ms in release). Each tile
  row is re-ranked to a permutation of 0..544, so every pass still gets its weight share within ±1 px per period;
* the tile is laid on the pass-local lattice: tile row = (y − Y0) div 8 + offset, x shifted. Each (head row,
  row class y mod 8) gets its own pseudo-random offset and shift, so rows of different classes and different head rows are
  uncorrelated, as in the vendor's;
* interval rule, covering, weights, double-white second probe (u + 272), geometry and feeds are unchanged.
  The streaming encoder speed is unchanged (big_white 285 ms, wide_stream 817 ms vs 796 ms).

Tests (52 pass, clippy clean):

* the existing tests still pass: every pixel exactly once in all modes, double white twice by distinct passes,
  per-nozzle shares ±0.02 for Fine and double, geometry = encoder, Uni = Bi dots;
* `normal_mode_output_is_locked`: new hashes (the old ones are kept in the comment);
* `blue_noise_tile_rows_are_permutations_and_locked`: each tile row is a permutation, and the tile hash is fixed;
* `feather_mask_is_noise_like_in_the_pass_lattice` (synthetic, no capture data): for Standard and Fine, on Wa and
  K, the correlation at dx 1 and dy 8 is within 0.06 of the vendor's (−0.41 / −0.56), |corr| < 0.03 for dy 1…7, and the
  tonal strength is < 0.03;
* `capture_009_job_encodes_like_the_vendor`: encodes the real 9100 job, only when `OPENDTF_CAPTURES` is set
  (otherwise it skips): 50 passes n 0..49 at Standard and 125 at Fine, every pixel once. No capture-derived
  data is in the repo;
* ignored `dump_job_passes`: encodes any job file for these scripts.

An exact per-dot replica of the vendor test is not possible (§1, the table's generator is unknown); `verify.py`
§6 instead checks the branch's statistics against the decoded vendor passes.

## 6. Live print that would confirm it

On one film, same image, Standard, bidirectional, normal white: a solid K block, a flat pink tint (the one
that striped) and a 50 % gray ramp, each ≥ 30 mm tall.

1. Print with **main** (old lattice), then with **fix/weave-mask**. Compare under a loupe. Expected if §4 is
   right: the pink stripe texture weakens or turns into even grain; the K hairlines do not change.
2. Same image, **Unidirectional**, with the branch: separates any bidirectional registration effect.
3. If possible, the same image from Colorbox (Standard). If its K block shows the same hairlines, they are
   mechanical (feed or film). If it doesn't, compare the line spacing with 40 rows = 0.71 mm (the pass
   advance) and 320 rows = 5.6 mm (one weave cycle) to tell feed from head geometry.

## 7. Proven vs inferred

| Claim | Status |
|---|---|
| Vendor burst 3: 50 passes n = 0..49, every pixel once, 0 off ink; burst 2: 125 passes, same | proven |
| Vendor mask = fixed table keyed by (head row, y, x mod 544): 008 A = 009 on 5 733 742/5 733 742 keys; period 544 1 396 217/1 396 217 | proven |
| Keyed by y − Y0 rather than y | inferred here (all captures share Y0 = 144); learned that way from capture 005 |
| Vendor per-nozzle share = w(q)/51 within 0.0103 | proven |
| No drop-size feathering; plane 1 always in the plane-0 pass | proven (bursts 2, 3) |
| No column-parity/direction rule; head rows independent | measured (compare/analysis numbers above), not in verify.py |
| Vendor per-dot choice vs ours: agreement = chance (0.5798 vs 0.5797) | proven |
| Same per-row shares (mean diff 0.010), same end-nozzle reliance (≤ 0.003) | proven |
| Vendor: 2D noise-like in (x, nozzle) per row class, corr −0.41/−0.41, classes uncorrelated, tonal 0.011 | proven |
| Old lattice: independent across nozzles, tonal 0.163 | proven |
| New tile: every pixel once; vendor-like statistics in Standard and Fine | proven (`verify.py` §6 with `OPENDTF_RUST` = the branch) |
| The vendor table's generator; values beyond y − Y0 = 567 | open |
| Old lattice → fine stripe texture in tints | inferred (mechanism, not measured on film) |
| K hairlines are not caused by the mask | inferred (shares and seams identical, proven) |

## Scripts (`PYTHONDONTWRITEBYTECODE=1 python3 <script>` from this directory)

Environment: `OPENDTF_CAPTURES` (captures root), `OPENDTF_CACHE` (scratch dir for caches), `OPENDTF_RUST`
(repo or worktree whose encoder to run, default this repo; it needs the `dump_job_passes` test from `fix/weave-mask`).

| File | Purpose |
|---|---|
| `dots.py` | Vendor burst → per-dot (r, y, x) → n dicts; our encoder via `dump_job_passes` decoded the same way; Python port of the old lattice mask |
| `vendor008.py` | Capture 008 A decode and the cross-session table check |
| `compare.py` | `--burst 3|2 --ours old|new`: every statistic in §2–3 |
| `verify.py` | Re-checks the proven claims; ends with **ALL PASS** |
