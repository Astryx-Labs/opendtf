# Capture 009: feather, print direction, cutter (analysis only)

Source: `$OPENDTF_CAPTURES/009/usb-009-20261219-071303.pcap` (USBPcap, full payload,
printer = USB device **10**) and `tap-9100/` (the six RIP jobs). There is no 21005 tap (Colorbox's control
link was not intercepted), so **no setting change is visible directly**; everything below is inferred from
what the driver sent to the printer. Nothing here came from a vendor binary, and nothing here talked to USB.
Every claim marked *proven* is checked by `verify009.py`
(`PYTHONDONTWRITEBYTECODE=1 python3 verify009.py` → **ALL PASS**, 54 claims, 2 682 individual checks, about 80 s).
Notation follows `../pass_analysis/PASS_SPEC.md`: `W a=v` write, `R a` read, K = 1.8829 X steps per encoder
count, "count" = latched `0x417C`, STEP/LEAD/D as in `../double_white/DOUBLE_WHITE.md`.

| Fact | Value |
|---|---|
| Job file | all six 9100 jobs byte-identical (2 736 048 B; layer A, 2559 × 855 px, 5 channels, Y0 = 144). Every setting is applied by the driver |
| Windows-log URB counts | count EP 0x01 **submissions**, including zero-length packets, and bytes include the 27-byte USBPcap header: 967 = 205 data + 762 ZLP submissions; 259 267 869 = 259 241 760 + 27 × 967 (proven, 7/7 groups) |
| The 81-byte "blip" at 07:21:49.304–.322 | 3 zero-length EP 0x01 submissions (27 B header each), 0.001–0.03 s after job 5's `4008=51`. It is the normal end-of-job ZLP flush, pushed 22 s later by the cut sequence (proven). No data |
| Capture start | the tail of a driver start-up (register block, idle motor, cap 3350) at 07:13:04–07:13:07, then idle |

---------------------------------------------------------------------------------------------------

## 0. Burst identity (read first): the mapping is partly wrong

| Burst | Job (start → end) | Passes | Weave STEP | White prints / head row | Direction | After the last pass | Most likely settings |
|---|---|---|---|---|---|---|---|
| 1 | 07:15:19.197 → 07:16:21.504 | 125 | 16 | **2** (1–3, mean 2.000) | Bi | park | feather 70, **double** white |
| 2 | 07:16:51.427 → 07:17:53.577 | 125 | **16** | **1** | Bi | park | feather **100**, **normal** white |
| 3 | 07:18:07.277 → 07:18:37.944 | 50 | 40 | 1 | **Bi** | park | feather 70, normal, Bi: **the baseline** |
| 4 | 07:18:58.549 → 07:19:45.323 | 50 | 40 | 1 | **Uni** | park | Unidirection |
| 5 | 07:20:43.124 → 07:21:49.303 | 50 | 40 | 1 | **Uni** | park + **feed +100 mm, cut, feed −60 mm** | Uni + the cutter setting that cuts |
| 6 | 07:22:05.831 → 07:22:53.242 | 50 | 40 | 1 | **Uni** | park only; **nothing** until the capture ends at 07:23:54 | Uni + a cutter setting that did nothing here |

Proven (verify009.py): pass counts, STEP (every dot lands on ink with the STEP-16/LEAD-1428 or STEP-40/LEAD-1404
geometry and nowhere else), print counts per pixel, directions (0x410B bit 4 and the move direction of every
pass), and the cut sequence being in burst 5 only.

Contradictions with the working mapping:

1. **Burst 2 is normal white, not double.** Every white pixel is printed exactly once per head row (same 5 307 054
   dots as burst 3), but with the 125-pass STEP-16 weave. This matches the user's NOTES.txt ("Job 2 feather 100,
   normal white"), not the coordinator's guess. Same size as burst 1 because the pass count and widths are
   the same; burst 1 has 4.5 M more white dots.
2. **Bursts 5 and 6 are unidirectional, not bidirectional.** All 50 passes AWAY, with return moves, and their
   raster is **byte-identical to burst 4** (150/150 buffers). Direction was evidently left on Unidirection after
   job 4 (the run sheet's "Bidirection" job was skipped).
3. **The forward-then-back film movement happened after burst 5, not burst 6.** Burst 6 has no cutter
   activity at all (no `401E=0x10`, no `40A1=0x18`, no long feed, no cutter-profile move) in the job or in
   the 61 s after it. So either the user's "auto cutter fed forward and back" observation belongs to burst 5,
   or the two cutter settings were swapped. Which UI setting produces the sequence is **not provable without
   the 21005 control tap** (see §6).

Burst 4's identity (Q4): it is the unidirectional print; it is not a repeat of burst 3 (25 of 50 buffers
differ, every pass is AWAY with a return move). Bursts 5 and 6 are reprints of burst 4's raster.

Timeline (USB):

| Time | What |
|---|---|
| 07:13:04.6–07:13:07 | end of a driver start-up: `4004=01`, `400A=52`, `40E0=00`, `40DC..DF`, idle motor, cap (tray 3350) |
| 07:15:19.197 | job 1 (STEP 16, double): first arm 07:15:27.344, 125 passes, last pass done 07:16:18.735 |
| 07:16:51.427 | job 2 (STEP 16, normal): first arm 07:16:59.514, last pass done 07:17:50.914 |
| 07:18:07.277 | job 3 (STEP 40, Bi): first arm 07:18:15.225, last pass done 07:18:35.921 (20.7 s of printing) |
| 07:18:58.549 | job 4 (Uni): first arm 07:19:06.622, last pass done 07:19:42.631 (36.0 s) |
| 07:20:43.124 | job 5 (Uni): first arm 07:20:51.214, last pass done 07:21:27.445 (36.2 s) |
| 07:21:28.193–07:21:48.74 | **park, feed +28 665, cut traverse, feed −17 199** (§3) |
| 07:21:49.303 | job 5 end (`4008=51`), ZLP blip, flash bookkeeping, cap at 07:21:51.019 |
| 07:22:05.831 | job 6 (Uni): first arm 07:22:14.024, last pass done 07:22:50.490 (36.5 s), job end 07:22:53.242, cap |
| 07:22:55–07:23:54 | idle only |

Between jobs there are **only** idle writes (`4008=11` heartbeat, `4108=00/08` latch): toggling the cutter,
direction, feather or white volume in Colorbox sends nothing to the printer (proven, 5/5 gaps). Settings
take effect only inside the next job.

---------------------------------------------------------------------------------------------------

## 1. Feather Size (Q1)

### 1.1 What changes: the weave step, and with it the overlap weights (proven)

Compare burst 3 (feather 70, normal white) with burst 2 (feather 100, normal white):

| | Feather 70 (burst 3) | Feather 100 (burst 2) |
|---|---|---|
| geometry | `base(n) = Y0 − 1404 + 40n + D[n%8]` | `base(n) = Y0 − 1428 + 16n + D[n%8]` |
| passes for this job | 50 | 125 |
| passes covering a row | 2–3 | 5–6 |
| per-nozzle weight | `min(q−89, 40, 180−q)` colour, `min(q+1, 40, 90−q)` white | same with 16 |
| Σ weights per row | 51 | 75 |
| feeds | 222 216 172 214 212 186 224 170 … | 100 96 50 92 90 66 102 50 … |
| prints per pixel | colour 1, white 1 per head row | colour 1, white 1 per head row |

This is exactly the STEP-16 geometry that capture 008 attributed to double white, here **with normal white**.
D, VOFF, the nozzle ranges, the buffer layout, E, the fire windows, the X profile and the head constants do
not change. Measured per-nozzle shares match `m·w(q)/(91−STEP)` within 0.03 on every head row of bursts 1–3
(K, C, M, Y, Wa, Wb; typically ≤ 0.014).

So "Feather Size" is **not a separate mask or ramp parameter** in this data: the ramp length always equals
STEP, and the vendor's per-pixel choice is a fixed table per STEP:

* **Burst 1 vs 2 (feather 70 + double vs feather 100 + normal): the colour dots are identical, pass by pass,
  in 125/125 passes, and burst 2's white dots are a subset of burst 1's in every pass** (proven). So the vendor's
  mask depends only on STEP, and double white = the normal STEP-16 white assignment plus a second print in
  another covering pass (burst 1: 1–3 prints per head row, mean 2.000, like 008 B).
* The pass count, the feeds and the per-pass registers change only through STEP (feeds follow PASS_SPEC §5 with
  the burst's STEP, 444/444 + 6 zero last feeds; `0x4130/4134/4138/4144` formulas 450/450). No new register.

### 1.2 Mapping 0–100 onto the model: not derivable from two points

| Feather | White | STEP (observed) |
|---|---|---|
| 70 | normal | 40 (bursts 3–6, captures 005, 008 A) |
| 100 | normal | 16 (burst 2) |
| 70 | double | 16 (burst 1, 008 B) |

STEP must be a multiple of 8 (the D interleave), and 8…88 are the candidates. Two settings give two values;
a linear fit through them would predict STEP 96 for feather 0, which is impossible, so the map is a table or
a step function. It is also not yet known whether double white **forces** STEP 16 or only happens to coincide
with it at feather 70, nor what feather 100 + double does (STEP 8?). **Needed:** a feather sweep (§6).

---------------------------------------------------------------------------------------------------

## 2. Print direction (Q2)

### 2.1 What the registers show (proven, 150 uni passes vs 50 + 250 bi passes)

| | Bidirection (burst 3) | Unidirection (bursts 4–6) |
|---|---|---|
| `0x410B` DIR | 0x10 for n even, 0x00 for n odd | **0x10 for every pass** (arm 0x10 → 0x11 → 0x10) |
| `0x4130` | X0 + 2976 (AWAY), X1 + 3550 (HOME-WARD) | **X0 + 2976 for every pass** |
| `0x4134`, `R 0x4138`, `R 0x4144` | W, W−1, ΣW·360 | unchanged |
| print move | tab 1600, div 16 058 228, AWAY / HOME-WARD alternating | same profile, always AWAY |
| return move | none | **HOME-WARD after every pass but the last** (49/job) |
| feeds | PASS_SPEC §5 | identical (the weave still uses n; only the direction decouples from n) |
| raster | n odd laid out HOME-WARD (`col = X1 − x + 562 − o[r]`) | **every pass laid out AWAY** (`col = x − X0 + o[r]`) |
| pixel assignment | | **identical to Bi**: same (r, x, y, plane) set in 50/50 passes; the 25 even buffers byte-identical |
| arm-to-arm period | 0.415 s | 0.728–0.737 s |
| printing time (first arm → last pass done) | 20.7 s | 36.0–36.5 s (1.75×) |

The buffer column order of the odd passes is therefore **mirrored** relative to Bi (it is the AWAY layout
instead of the HOME-WARD one), and the bidirectional 12-count flight-time offset (PASS_SPEC §3.1) disappears.

### 2.2 How unidirectional printing returns the carriage (proven)

Per-pass order in Uni (147/147 passes checked for the order):

```
 ... pass k fires (410E 04/00 ... 05) ; R 4138 ; Y feed (as in Bi) ; R 4144 ; 4120/4150 constants
 wait 400F == 0x19 (print profile done)
 latch POS (x2-3), upload the buffer for pass k+4 (if any), latch POS
 R/W 400A=72 ; R/W 40E0=30 x2 ; W 4060..406F = 0x7FFFFFFF      ; fire enables re-asserted (as before a print move)
 R 400B ; W 400B=42 ; R 400B ; W 4AE0=00
 RETURN: tab 1600, div 13 649 366, len = floor(K*(p - (0x4130[k+1] - 850))), trigger 44/41/40 (HOME-WARD)
 wait 400F == 0x19
 normal arm of pass k+1 (PASS_SPEC §3 steps 2-15) with DIR = 0x10, then the AWAY print move
```

* **Target:** the pre-roll point of the next pass, `0x4130(next) − 850`, so no separate positioning move is
  needed (147/147 exact with p = one of the POS values latched after the pass; the vendor again uses an in-flight
  read, usually the second-last).
* **No firing during the return** (proven indirectly): nothing is armed (the arm comes after the return), and
  `R 0x4144` equals ΣW·360 after every pass, so no column is consumed outside the print moves.
* **Profile:** tab 1600 (same ramp table as printing), divider 13 649 366 instead of 16 058 228. Measured mean
  speed 27 000 steps/s vs 22 600–23 000 steps/s for print moves (ratio 1.18 ≈ 16 058 228/13 649 366 = 1.176),
  so the divider is inversely proportional to the cruise speed (inferred). A return of ~8 240 steps takes 0.305 s.
* The print move of every Uni pass fits PASS_SPEC §4.1 (`T = far + 850`, 150/150). The first pass still gets the
  positioning move (tab 1600, div 38 519 772) to `0x4130 − 850`. Parking after the last (AWAY) pass starts
  from ~6 780 counts instead of ~2 280 (park fast 12 477–12 525 steps vs 4 029).

---------------------------------------------------------------------------------------------------

## 3. The cut (Q3): burst 5

### 3.1 Exact sequence after the last pass (proven, `verify009.py` checks order and values)

```
07:21:27.445  last pass done (410E=05), R 4138, zero feed, R 4144, constants        (as every job)
07:21:27.900  disarm: 40E0 30->20->00, 400A=52, 4060..6F                                (as every job)
07:21:28.193  PARK FAST HOME-WARD 12 525 = floor(K*(6794-142)), tab 400, div 45 503 527 (!)  ; other jobs: tab 850/div 28 075 867
07:21:30.684  park slow HOME-WARD 246 = floor(K*131), tab 50, div 1 817 292 157  -> POS -7 ... 3
07:21:31.264  FEED FORWARD: R 40A4 (=00), R 40A1 (=1A); W 40A4=04, 40A1=1A, 4080..81=800, 4084..87=28 665,
              408C..8F=45 432 303; R 40A0; W 40A4=01; R 40A0 (=00 busy); W 40A4=00
              -> 40A0 00 ... 08 ... 09 at 07:21:35.07 (3.8 s)              28 665 steps = 100.00 mm
07:21:35.095  R 4A0C (=00), 4A0E (=00), 40C0 (=38)   x2                    ; tray down / uncapped
07:21:35.221  X AWAY 26 steps, tab 850, div 77 743 178 (new profile)          ; POS 3 -> 20
07:21:35.327  R 401F ; W 401E=10, 401F=00                                    ; CUTTER ON (bit 4)
07:21:35.439  X AWAY 22 417 steps, same profile                              ; ~2 360 counts/s (~83 mm/s)
07:21:40.493  POS 11 951 ; R 401E (=10), R 401F ; W 401E=00, 401F=00          ; CUTTER OFF after 5.165 s
07:21:40.494  R 4A0C, 4A0E, 40C0 ; POS 11 938
07:21:40.612  X HOME-WARD 22 478 = floor(K*11 938), same profile              ; computed from position -> POS -16
07:21:45.997  R 4A0C, 4A0E, 40C0
07:21:46.005  X AWAY 30 = floor(K*16), tab 50, div 1 817 292 157             ; the clean's correction rule -> POS 3
07:21:46.382  FEED REVERSE: R 40A4 (=00), R 40A1 (=1A); W 40A4=04, 40A1=18, 4080..81=800, 4084..87=17 199,
              408C..8F=45 432 303; R 40A0; W 40A4=01; R 40A0 (=00); W 40A4=00
              -> 40A0 00 ... 08 ... 09 at 07:21:48.74 (2.4 s)              17 199 steps = 60.00 mm
07:21:48.903  disarm writes again (40E0=00, 400A=52, 4060..6F)
07:21:49.233  flash read x8 ; 07:21:49.303 W 4008=51, 4108=88 (job end) ; ZLP blip ; flash program x2 ; idle motor
07:21:51.019  cap (40C0=3A, tray 3350; 400B=C2/C6/C3/C2 because 400B bit 1 is left over from the AWAY correction)
```

Net film movement: +100 mm − 60 mm = **+40 mm** after the print.

### 3.2 The reverse feed (decoded for the first time)

* **Register:** `0x40A1`. Every forward feed in captures 005–009 writes 0x1A; the reverse feed writes **0x18**
  (bit 1 cleared). Everything else is the normal feed block (`40A4` 04 → 01 → 00, `4080` table, `4084` length,
  `408C` divider, busy on `40A0`) (proven, 1 reverse feed in the capture). "Bit 1 = direction, 1 = forward"
  is inferred from this one sample plus the user's observation that the film went back.
* **The value is persistent:** job 6's first feed reads `40A1 = 0x18` and writes 0x1A back (proven). OpenDTF
  must always write the full value before a feed (`motion.rs::y_feed_writes` already writes 0x1A every time).
* **Long-feed profile:** both cutter feeds use YTAB = **800** (the print feeds cap it at 600) and
  YDIV = floor(1 135 807.6 × √1600) − 1 = 45 432 303 (§5.2 on the constant). 100 mm took 3.8 s, 60 mm 2.4 s.
* Distances are exact millimetres at 286.65 steps/mm: 28 665 = 100.00 mm, 17 199 = 60.00 mm.

### 3.3 Cutter X motion (proven for this one sample)

* New profile **tab 850, div 77 743 178** for all three long moves (slow: ~4 400 steps/s).
* Out: 26 steps, cutter on, 22 417 steps. Total 22 443 steps = 11 919 counts commanded from home; the encoder
  showed 11 951 at the end. **This is far beyond the print range** (max commanded in all print jobs ≈ 6 900;
  PASS_SPEC's safety limit is 7 000) and beyond the nozzle-check excursion (10 800).
* Back: computed from the latched position (`floor(K × count)`), then the maintenance correction move
  (MAINT_SPEC / CAPTURE006 §0.3.2: count ≤ −10 → AWAY `floor(K × −count)` with the slow park profile).
* Whether 26 and 22 417 are fixed constants or derived from a setting (film width, cutter position) cannot be
  told from one sample (open).

### 3.4 What the toggles send, and when the cut fires

* **Toggling a cutter setting sends nothing to the printer** (proven: only idle writes between jobs). The
  setting is applied by the driver at the end of the next job.
* The cut fires **after the last pass, the zero feed, the disarm and the park**, i.e. after printing is
  complete: the forward feed starts 3.8 s after the last pass finished, the cut traverse 7.8 s after, and
  the job ends 21.9 s after the last pass (vs 2.0–2.8 s for jobs without the cut).
* The park before the cut uses the slower profile (tab 400, div 45 503 527), the same one capture 008 used for
  its mid-job maintenance park. Jobs without the cut use tab 850/div 28 075 867 (proven 6/6).
* Burst 6 (the other cutter setting) fired nothing within 61 s of its end (proven). An automatic cutter that
  cuts at the start of the next job, after a film length, or only on request would all look like this.
* Flash bookkeeping (never replicate): the counter word at +0x004 of the flash page increments by 1 per job
  and by **2** for burst 5 (16, 17, 18, 19, **21**, 22; proven), so the vendor counts the cut as an extra
  operation (inferred).

### 3.5 Safety-relevant state around the cut

* **`0x401E` bit 4 (0x10) = cutter** (inferred: on only during the AWAY traverse, off before the return). It shares
  the register with the **cap pump (bit 1)**: the vendor writes the whole byte (`401E=10` also means pump off).
  401E is written only 0x00, 0x02 (pump at job start) and 0x10 (once) in the whole capture (proven). The vendor
  reads 401F before switching on and 401E/401F before switching off. The driver also polls `R 401E` at 1 Hz
  when idle.
* Before each cutter X move the vendor reads `4A0C=00, 4A0E=00, 40C0=38` (tray at the sensor, head uncapped),
  as before maintenance X moves (proven). The cut starts with the carriage at home (count 3) after the park.
* No new status bits: during the cut `400D=0x60`, `400F` 0x10/0x18/0x19 as for any move, `410F` 0x0B/0x1B/0x2B/0x3B,
  `4A0D=00`, `40B3=03`, `40A0` 00/08/09. There is no cutter sensor or interlock register visible on USB.
  The safety-stop latch (PASS_SPEC §11: `400F` bits 0x24, `400D=0x75`) was never set.
* The reverse feed runs with the carriage parked at home and the cutter off.

---------------------------------------------------------------------------------------------------

## 4. Anything else that differs (Q5)

| Item | Finding |
|---|---|
| job start (all writes up to the first arm) | identical in all six jobs except the first pass's `0x4134` and, in job 6, `400B` C2/C6/C3/C2 for the tray seeks (read-modify-write keeps bit 1 from the cut's last AWAY move; the same thing happens in CAPTURE006 §1.1). Harmless |
| head constants 0x4120–7, 0x4150–B, 0x4128, 0x412C, 0x4160 | identical in all six (PASS_SPEC values) |
| 5 s pump/DE pause, positioning, parking formulas | unchanged; park profile differs only before the cut (§3.4) |
| buffer sizes burst 1 vs 2 | differ by 64 columns (46 080 B) in total because the extra white dots change some passes' X0. 45/125 buffers are byte-identical |
| mid-job maintenance stop (008 B) | not seen. Bursts 1–2 printed for 51.4 s from the first arm; 008 B stopped after 61.7 s. Consistent with a ~60 s timer but does not test it |
| YDIV constant | 1 135 807.6 gives one too many for 2·YTAB = 100 and 1600 (perfect squares): the vendor's constant is in [1 135 807.5981, 1 135 807.6). `floor(1 135 807.599·√(2·YTAB))` fits all 18 distinct (YTAB, YDIV) pairs of the capture |

---------------------------------------------------------------------------------------------------

## 5. Implementation guidance for `crates/opendtf-protocol` (not implemented)

### 5.1 Weave step as its own parameter (feather)

`WhiteVolume::step()` currently ties STEP to the white volume. Split it:

```rust
pub enum WeaveStep { Standard /* 40 */, Fine /* 16 */ }      // later: any multiple of 8 once a sweep confirms it
impl WeaveStep { fn rows(self) -> i64 { match self { Standard => 40, Fine => 16 } } }
pub struct WeaveParams { step: WeaveStep, white: WhiteVolume, direction: PrintDirection }

effective_step = if white == Double { Fine } else { step }      // what the vendor did at feather 70 + double
LEAD           = 1444 - STEP          (holds for 40 and 16)
weight_sum     = 91 - STEP            weight(q) = min(ramp, STEP, ramp)   (unchanged formulas, STEP from params)
MAX_COVERS     = ceil(90/STEP) + 1    (6 for 16; size for the smallest STEP allowed)
white_prints   = 1 (Normal) | 2 (Double), independent of STEP
```

* Everything that calls `v.step()`, `v.lead()`, `v.weight_sum()` (base, image_row, weight, covering, feed_steps_for,
  n_end) takes the effective STEP instead of the white volume.
* Our `Feather` lattice already generalises: the vendor's colour assignment depends only on STEP (burst 1 vs 2),
  and double white is "the normal assignment plus a second covering pass", which is what `ranks()` does with `u2`.
* UI: until the sweep (§6), expose "Feather: Standard (70) / Fine (100)" mapping to STEP 40 / 16 rather than a 0–100
  slider. Reject other values.
* Tests: `feed_steps_for(Fine, normal white, 0..9)` = [100, 96, 50, 92, 90, 66, 102, 50, 102] (burst 2 = burst 1);
  colour printed once and white once per head row with `Fine + Normal`; per-nozzle share ±0.02 of `w(q)/75`.

### 5.2 Print direction

```rust
pub enum PrintDirection { Bidirectional, Unidirectional }
pass_direction(n) = if Uni { Away } else if n % 2 == 0 { Away } else { Toward }
```

* `weave.rs` line ~320 (`direction: if n.is_multiple_of(2)`) and the tests that assume n parity must use
  `pass_direction(n)`. The buffer layout, `fire_start()` and `run_out()` already follow `Pass::direction`, so a
  Uni pass gets the AWAY layout and `0x4130 = X0 + 2976` automatically. The feeds keep using n.
* Job loop for Uni, after pass k's feed is started and before arming k+1:
  `return_move(T = pass[k+1].fire_start() − 850)`: HOME-WARD, `Profile { table: 1600, divider: 13_649_366 }`,
  `steps = S − round(T·K)` from the **commanded** counter S (PASS_SPEC §4.3), never from an in-flight read;
  wait for `400F` bit 0 and check the encoder at rest (|enc − S/K| ≤ 25) before arming. Skip the positioning
  move (the return already lands on the pre-roll point). Re-asserting 400A/40E0 before the return is what the
  vendor does but is not required for the move; keep the arm after the return so nothing can fire on the way back.
* Expect 1.75× the printing time (0.73 s vs 0.415 s per pass at High).
* Parking after an AWAY last pass starts near 6 800 counts: the existing park formula handles it.

### 5.3 Reverse feed and the cut sequence

* `motion.rs`: add `FeedDirection { Forward, Reverse }` to `YFeed`; `y_feed_writes` writes `0x40A1 = 0x1A` or
  `0x18`. Keep writing 0x1A explicitly on every forward feed (the register is sticky). Long feeds use
  `table = min(steps/2, 800)` (the vendor's 100 mm and 60 mm feeds used 800; print feeds use 600 and must
  stay byte-exact, so make the cap a parameter: 600 for weave feeds, 800 for media feeds).
* Use `Y_DIVIDER_PER_SQRT_STEP = 1_135_807.599` (or subtract 1 when 2·table is a perfect square) to match the
  vendor for tables 50 and 800.
* Raise `Y_MAX_FEED_MM` only for a dedicated `media_advance(mm)` operation (≤ 100 mm forward); allow reverse
  only as `media_retract(mm)` with mm ≤ the forward feed just made **in the same operation** and ≤ 60 mm, so
  the film is never pulled back past its print start. Require the carriage parked (|count| ≤ 15) and the
  cutter off for any feed.
* `cut()` (vendor-equivalent, all moves computed from S, like the maintenance primitives in CAPTURE006 §5.1):

```
pre:  job finished and disarmed (40E0=00, 400A=52), carriage parked |count| <= 15, 400F bit 0,
      400F & 0x24 == 0, 400D == 0x60, tray at sensor: R 4A0C & 2 == 0, 4A0E == 0, 40C0 == 0x38
1  media_advance(28 665 steps = 100 mm)  (40A1=1A, table 800, divider 45 432 303); wait 40A0 == 0x09 (<= 6 s)
2  re-read 4A0C/4A0E/40C0 ; x_move(26, AWAY, tab 850, div 77 743 178)
3  R 401E, 401F ; W 401E=0x10, 401F=00            (cutter on; pump bit 1 is 0 by construction)
4  x_move(22 417, AWAY, same profile)             commanded end 11 919 counts; wait 400F bit 0 (<= 7 s)
5  W 401E=00, 401F=00 ; R 401E == 00              (cutter off BEFORE any return move)
6  re-read 4A0C/4A0E/40C0 ; x_move(S, HOME-WARD, same profile) back to S = 0
7  settle, latch; if count <= -10: AWAY floor(K*|count|), tab 50, div 1 817 292 157
8  media_retract(17 199 steps = 60 mm)  (40A1=18, table 800, divider 45 432 303); wait 40A0 == 0x09
9  then the normal job end (4008=51/11, 4108=88, idle motor, cap). No flash bookkeeping.
```

* **Safety limits:** this is the only operation allowed beyond the 7 000-count print limit; give it its own
  hard limit (commanded end ≤ 12 000 counts) and refuse it unless it starts from home with S = 0. Never replay
  the captured lengths from another start position (MEMORY: motion safety). `401E` bit 4 must be cleared on
  **every** exit path (abort, error, `Drop for Printer`), exactly like the pump bit (PASS_SPEC §12): the abort
  path should write `401E=00`, which clears both. Never set bit 4 while the pump bit is on or during printing.
* Treat the cutter as opt-in (`CutMode::{Off, AfterJob}`) and do not wire it to a UI toggle until the user
  confirms which Colorbox setting it corresponds to and that a physical blade cut the film (§6).

---------------------------------------------------------------------------------------------------

## 6. Open questions and the next Windows capture

1. **Which Colorbox setting produces the cut?** The data says the cut followed burst 5; the user's notes put
   "forward then back" on the automatic-cutter job (6). Did the film actually get cut, and where (the knife's Y
   position relative to the head)?
2. What "automatic cutter" does, if not this (cut at the next job's start, after a length, a count?).
3. Are 26 / 22 417 steps and +100 / −60 mm fixed or set by a cutter submenu?
4. Feather 0–100 → STEP, and feather 100 + double white.
5. Whether double white forces STEP 16 regardless of feather.

**Extra print needed: yes.** Same setup as 009 (10 mm KCMYRGW patches at X = 0, Y = 0, Speed High, film ≥ 400 mm),
but **restart Colorbox after starting both taps** so the 21005 control link is recorded (that shows every
setting change). One setting change per job, wait until idle (≥ 90 s) between jobs, note the times:

| # | Settings | Purpose |
|---|---|---|
| 1 | Bidirection, normal white, feather 70, both cutters Off | baseline; confirms direction reset |
| 2 | Manual Cutter **On** (Automatic Off) | which toggle gives the +100/−60 cut; photograph the submenu; say whether the film was cut |
| 3 | Manual Off, Automatic Cutter **On**; print, wait 2 min, then print once more | whether auto cuts after the job, before the next, or never |
| 4–8 | Cutters Off; Feather **0, 30, 50, 80, 90** (normal white) | the feather → STEP table |
| 9 | Feather **100** + **double** white | whether double changes STEP further |

Jobs 4–9 can use the same image (each ~25–60 s). If time is short, jobs 1–3 matter most (cutter safety).

---------------------------------------------------------------------------------------------------

## 7. Proven vs inferred

| Claim | Status |
|---|---|
| Six jobs; windows; payload per burst; Windows URB counts = submissions incl. ZLPs, +27 B each; blip = 3 ZLPs after job-5 end | proven |
| Bursts 1–2 STEP 16 / LEAD 1428, bursts 3–6 STEP 40 / LEAD 1404 (all dots on ink, 0 violations) | proven |
| Burst 1 white 1–3× (mean 2.000); bursts 2, 3 white 1×; colour 1× everywhere | proven |
| Burst 1 vs 2: identical colour dots; burst 2 white ⊂ burst 1 white (125/125) | proven |
| Per-nozzle shares = m·w(q)/(91−STEP), ramp = STEP, for bursts 1–3, all head rows (≤ 0.03) | proven |
| Feather 100 → STEP 16 with normal white; feather 70 → STEP 40 | inferred (the settings themselves are not on USB; consistent with the user's notes) |
| Feather 0–100 map; double + feather 100 | open |
| Bursts 1–3 bidirectional; 4–6 unidirectional; 4 = 5 = 6 raster byte-identical; 3 vs 4 same dots, odd buffers mirrored | proven |
| Uni: 0x4130 = X0+2976, DIR 0x10, print move PASS_SPEC §4.1, return move to next pre-roll with tab 1600/div 13 649 366 (147/147), order pass → return → 400F=19 → arm | proven |
| No firing during returns | proven indirectly (R4144 = ΣW·360 after every pass; nothing armed) |
| div ∝ 1/speed | inferred (measured 1.18 vs 1.176) |
| Cut sequence values and order (burst 5); +100.00 / −60.00 mm; 40A1=0x18 once; 401E=0x10 once, 5.165 s, AWAY only | proven |
| 40A1 bit 1 = feed direction; 401E bit 4 = cutter | inferred (one sample each, plus the user's observation) |
| 40A1 sticky across jobs | proven |
| Setting toggles send nothing on USB | proven (5/5 gaps) |
| Burst 6 had no cutter activity through capture end | proven |
| Which UI setting caused the cut | open (needs the 21005 tap) |
| Park profile before the cut 400/45 503 527 | proven (1 sample) |
| Flash counter +2 at the cut job | proven (data); meaning inferred |
| YDIV constant 1 135 807.599 (18/18 pairs) | proven |

## Scripts (run with `PYTHONDONTWRITEBYTECODE=1 python3 <script>` from this directory; not `-I`)

| File | Purpose |
|---|---|
| `cap009.py` | Capture parser (device 10). Ops cached in `$OPENDTF_CACHE` (scratch dir); EP 0x01 payloads are read lazily from the pcap. `buffers(lo, hi)` reassembles pass buffers |
| `sem9.py` | Semantic timeline (reuses `pass_analysis/sem.py`): `python3 sem9.py 07:21:27 07:21:50` |
| `passtab9.py` | Job windows (from the `4008=51` writes) and per-arm register table incl. return moves: `python3 passtab9.py 4` |
| `feather9.py` | Dot placement with the STEP-16/40 geometry, per-nozzle shares vs the model: `python3 feather9.py 1 2 3` |
| `dirfit.py` | Print-move and Uni return-move fits |
| `verify009.py` | Re-checks every *proven* claim; ends with **ALL PASS** |

## User report (2026-12-19, after the analysis)

- The forward-then-back film movement came with the **Automatic Cutter** setting, and the film **was cut**.
- In the capture, the cut sequence follows **burst 5**, and burst 6 has none. So by the time burst 5 was sent, the automatic setting was in effect. Two possible reasons: it was switched on before job 5, or a setting change only reaches the printer with the next job. Neither is proven, because 21005 wasn't tapped.
- Working conclusion: **Automatic Cutter = run the cut sequence (§Q3) after the print.** What Manual Cutter does is still open.

## Live confirmation on the M1630 Pro (2026-12-19, OpenDTF on macOS)

All of these were driven by OpenDTF's own computed sequences. No captured motion was replayed.

| What | Result |
|---|---|
| Reverse feed (`40A1` = 0x18) | `opendtf feed --mm 5`, then `--reverse`: the film returned to its start. **Bit 1 of `40A1` = feed direction is proven.** |
| Feather Fine (16-row step) | Test square, 89 passes vs 36 at Standard. Looks smoother, with less banding. |
| Unidirectional | Test square, 36 passes, all away from home. Computed returns, no firing. Prints cleanly. |
| Cut (§Q3) | `opendtf cut`: film +100 mm, cutter on 5.9 s while traversing to 11,930, off before the return, home, film −60 mm, capped. **The film was cut all the way across. `401E` bit 4 = cutter is proven.** |
