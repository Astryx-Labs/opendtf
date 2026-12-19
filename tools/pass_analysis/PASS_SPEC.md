# Print-pass sequencing spec (capture 005, analysis only)

Source: capture 005 (`u.pcap`, USBPcap, device 4), print jobs strip, t01–t13. Every number below
was checked by a script in this directory. No vendor binary was read, and nothing here talked to USB.
Re-run with `python3 passes.py && python3 verify.py` (the capture path comes from `ops.PCAP` or the
`OPENDTF_PCAP` environment variable).

Notation: `W a=v` is a register write, `R a` a read, `R a==v` a poll that waits for v. Multi-byte
registers are little-endian. "count" means a carriage encoder count (latched `0x417C–F`). "step"
means an X motor step (`0x4054` length). K = 1.8829 steps/count.

Evidence counts below are taken over **99 printed passes in 14 jobs**: strip 50, t11 34, t10 3, t09 2,
and 1 each for t01–t08, t12 and t13.

---------------------------------------------------------------------------------------------------

## 0. Corrections to earlier notes

* **t11 has 34 passes, not 31.** The job window in `raster_model.JOBS_005` ends at 13:33:09.4 (+1.5 s),
  but t11 keeps printing until 13:33:12.45. With the full window (0x4108=0x88 at job start to
  0x4108=0x88 at job end), the raster model reproduces **all 14 jobs byte-exactly with the pass-count
  cutoff `N` disabled** (`recheck_raster.py`). So the "driver drops passes n ≥ N / t11 loses 6 rows"
  rule is a capture-window artefact. Nothing is dropped.
* **PROTOCOL §7 "no per-pass register writes" is wrong.** Every pass is armed individually (§3 below).
* **The Y scale is 286.65 steps/mm, not 285.8.** 285.8 matches 40/85 feeds; 286.65 matches 85/85 (§5).
* **X move lengths are not relative to the encoder value.** The board executes every move in full,
  relative to the *commanded* end of the previous move (§4.3). The vendor computes lengths from an
  in-flight encoder read and gets away with it only because of its 850-count margins.

---------------------------------------------------------------------------------------------------

## 1. Pass geometry (from `tools/raster_model.py`)

For a pass n with buffer columns W, left image column X0 and right edge X1 (layer-A pixel coordinates):

```
W  = X1 - X0 + 563                      (99/99)
dir = AWAY (position increasing) if n even, HOME-WARD if n odd        (99/99)
```

Only passes containing ink are sent. Their n keeps counting through skipped passes.

---------------------------------------------------------------------------------------------------

## 2. Job start (before the first pass). Identical in all 14 jobs

```
R 4009 (=0x94)
W 4008=51, W 4108=88                       ; job reset (also clears FIFO counters 0x4040/0x4144)
R 4a0f (=20) ; W 4a0f=00 ; W 4078=00, 407b=00, 4079=00, 407a=00   ; cap/maintenance config (semantics unknown)
W 4008=51, W 4108=88
; short seek home:
R 400b ; W 400b=c0 ; R 40c0 (=3a) ; R 400b
W 4050..51=0x0190, 405c..5f=0x051B3085, 4054..57=1450 ; W 40c0=38 ; W 400b=c4,c1,c0
; (pass buffers 0..3 may be uploaded from here on; see §6)
R 401e,401f ; W 401e=02, 401f=00
W 412c..2f = 0x007DFFCE
W 4120..21 = 0x6234 ; W 4124..25 = 0x0024 ; W 4126..27 = 0x0024
W 4150..415b = 87 f9 23 ff 00 52 00 81 00 53 00 80
W 4160..61 = 0xFFFF
W 4128..2b = 0x0000BEBC
W 4130..33 = 0 ; W 4134..37 = 1
R 410b ; W 410b = (R | 0x10) ; R 410b ; W 410b = same ; W 410b=de
** fixed ~5.0 s pause (5.01–5.08 s in every job; only idle polling happens during it) **
R 410b (=de) ; W 4134=1 ; W 410b=5e ; W 410b=5e ; W 4108=0c ; W 410b=1e
R 401e,401f ; W 401e=00, 401f=00
R 410b (=1e) ; W 4134=1 ; W 410b=1e ; W 410b=5e ; W 4108=0c ; W 410b=1e
R 4a0c (=02)
; full seek home: same as above but 4054=0x7FFFFFFF ; wait 0x400F -> 0x12/0x13 (homed)
R 4a0c==00, R 4a0e==00, R 40c0 (=38)
W 4120.. / 4124.. / 4126.. / 4150..415b (same constants)
R 410b ; W 4134=1 ; W 410b=1e ; W 410b=5e ; W 4108=0c ; W 410b=1e
W 4060..406f = 0x7FFFFFFF x4
R 400a (=52) ; W 400a=72                    ; fire enable (bit 5)
R 40e0 (=00) ; W 40e0=10 ; R 40e0 ; W 40e0=30   ; head drive on (bit 4, then bit 5)
latch+read position (p_home ~ 2..5) ; R 413c
positioning move (§4.2), first pass's side
```

Constants: 0x412C, 0x4128, 0x4120–0x4127, 0x4150–0x415B and 0x4160 are **the same in all 14 jobs and
the nozzle check**. 0x4120–0x4127 and 0x4150–0x415B are rewritten (same values) after every pass. They
do not depend on the job or the pass.

---------------------------------------------------------------------------------------------------

## 3. Per-pass sequence (steady state). Verbatim order from t11/strip

Preconditions: the pass buffer is already in the FIFO (§6), and the previous move's profile has
finished (`0x400F` bit 0 set).

```
 1  wait R 400f == 0x19                       ; X profile done (0x10 = moving, 0x18 = decelerating)
 2  latch position (R 4108; W 4108=00; W 4108=08; R 417c..f; R 413c..f)
 3  R 410b ; W 410b = DIR                      ; DIR = 0x10 if AWAY (n even), 0x00 if HOME-WARD
 4  W 4130..33 = FIRE_START                    ; see §3.1
 5  W 4134..37 = W                             ; buffer columns
 6  wait R 40a0 == 0x09                        ; Y feed of the previous pass finished
 7  R 40a2 (== 0x03 in 99/99)
 8  R 410b ; W 410b=DIR ; W 410b=DIR|1 ; R 410e (== 0x06) ; W 410b=DIR      ; ARM (bit-0 pulse)
 9  latch position -> p (used for the move length in the vendor code)
10  R 400a ; W 400a=72 ; R 40e0 ; W 40e0=30 ; R 40e0 ; W 40e0=30       ; re-assert fire enables
11  W 4060..406f = 0x7FFFFFFF x4
12  latch position (logged only)
13  R 400b ; W 400b=(value read) ; R 400b ; W 4ae0=00
14  W 4050..51=1600 ; W 405c..5f=16058228 ; W 4054..57=STEPS (§4.1)
15  W 400b=46,43,42 (AWAY)  |  W 400b=44,41,40 (HOME-WARD)
16  poll R 410e: 0x04 (armed, waiting) / 0x00 (firing) ... until == 0x05 (pass complete)
17  R 4138..3b  (== W-1 in 99/99: columns fired - 1)
18  Y feed (§5): R 40a4 ; R 40a1 ; W 40a4=04 ; W 40a1=1a ; W 4080..81=YTAB ;
    W 4084..87=FEED ; W 408c..8f=YDIV ; R 40a0 ; W 40a4=01 ; R 40a0 ; W 40a4=00
    (after the last pass the same block is written with FEED=YTAB=YDIV=0)
19  R 4144..47 (= cumulative words consumed = sum of W*360 so far)
20  W 4120..27, 4150..415b (constants, §2)
21  upload the buffer for pass i+4, if any (§6)
```

The board does the firing by itself: the buffer columns are clocked out against the encoder while the
carriage crosses the window. The host only arms and moves.

### 3.1 0x4130 (fire start) and 0x4134 (columns): exact, 99/99

```
0x4134 = W
0x4130 = X0 + 2976          (AWAY,      n even) -> window [4130, 4130+W]   counts increasing
0x4130 = X1 + 3550          (HOME-WARD, n odd)  -> window [4130-W, 4130]   counts decreasing
```

Buffer column c fires at encoder count `4130 + c` (AWAY) or `4130 − c` (HOME-WARD). Combining this with
the raster model's column mapping, head row r prints image column x at encoder count

```
AWAY:      P = x + o[r] + 2976
HOME-WARD: P = x + o[r] + 2988          (o = K 0, C 64, M 249, Y 313, Wa 498, Wb 562)
```

So **1 encoder count = 1 720-dpi column**: the slope is exactly 1 across X0 ∈ {0, 64, 96, 352, 416, 432}
and X1 ∈ {21, 117, 365, 2495, 2511}. The 12-count difference between directions is a constant
bidirectional (flight-time) offset, and the job's x = 0 always lands at count ~2982 (there is no page
offset). The physical scale (counts per inch) has not been measured; 720/in is assumed.

Values at job start: 0x4130=0, 0x4134=1. Between passes, `W 4134=1` together with a 0x410B bit-6 pulse
is used only in the start-up handshake.

### 3.2 0x410B / 0x410E handshake

| 0x410B write | When | Meaning (inferred) |
|---|---|---|
| `R|0x10`, then `de` | job start | set up / head power (bit 7) |
| `5e`, `1e` with `0x4108=0c` and `0x4134=1` (×3) | job start, before the first pass | bit-6 pulse: reset/flush of the fire state |
| `DIR` (0x10 away / 0x00 home), then `DIR|1`, `DIR` | each pass | bit 4 = direction, bit 0 pulse = arm pass |
| `00` | after the last pass | (left at DIR) |

0x410E: `06` immediately after the arm, `04` while waiting for the window, `00` while firing (it can
alternate 04/00 several times on wide passes), and **`05` = pass complete**. The vendor polls until it
reads 05 (99/99 feeds were preceded by 410e=05).

---------------------------------------------------------------------------------------------------

## 4. X motion

Profiles (constant in all jobs; `tab` = 0x4050, `div` = 0x405C):

| Use | tab | div | trigger |
|---|---|---|---|
| print pass | 1600 | 16 058 228 | 46/43/42 or 44/41/40 |
| positioning (to the pre-roll point) | 1600 | 38 519 772 | 46/43/42 (or 44/41/40) |
| park, fast | 850 | 28 075 867 | 44/41/40 |
| park, final approach | 50 | 1 817 292 157 | 44/41/40 |
| seek home | 400 | 85 667 973 | c4/c1/c0, length 1450 / 0x7FFFFFFF / 3350 |

### 4.1 Print-move length: 98/99 exact

```
far(this)  = 4130 + W  (AWAY)     | 4130 − W  (HOME-WARD)          ; window exit edge
near(next) = 0x4130 of the next printed pass (its entry edge)
T = max(far + 850, near(next) + 850)   for an AWAY pass
T = min(far − 850, near(next) − 850)   for a HOME-WARD pass        (no next pass: drop that term)
STEPS = floor(1.8829 × |T − p|)
```

p is the position latched at step 9. The vendor reads the encoder twice there and uses the first read.
The single miss (t11 pass 27, 15 steps) comes from a third, interleaved read. The 850-count overrun
on both sides (pre-roll before the window and run-out after it) is the only free constant, and 850
fits all 99 passes.

### 4.2 Positioning move: 16/16 with the same read rule

Before the first pass, and whenever the next printed pass has the **same direction** as the previous one
(skipped passes: t10, n = 1 → 9 → 17), the driver issues a positioning move with the slower profile to

```
T = near(pass) − 850   if the pass is AWAY ;   T = near(pass) + 850   if HOME-WARD
STEPS = floor(1.8829 × |T − p|)
```

Examples: t01 4417 → 8316; strip 2554 → 4808; t10 4761 → 8964.

### 4.3 What a move means physically (important for safety)

* **Moves execute in full, relative to the previous move's *commanded* end point.** Over every job, the
  signed sum of all X steps from the job's home seek to the end of parking is **0 ± 7 steps (14/14 jobs)**,
  and the carriage ends at count −11…0.
* `0x400F` reads 0x10 while the step profile runs, 0x18 near the end, and **0x19 when the profile is done**
  (0x12/0x13 after a home seek: bit 1 = at home). The vendor issues every move only once bit 0 is set
  (171/171 move loads: 0x19, or 0x13 at home). But the encoder can still be moving at that moment: in t11 it moved 150 counts
  after 0x400F=0x19 (the carriage lags the commanded profile).
* At standstill, the commanded position (Σ steps / 1.8829) and the encoder agree to within **+4…+7 counts
  after a home-ward pass and +13…+17 after an away pass** (direction-dependent lag/backlash), ±2 at the
  park intermediate point and −11…+1 at the end (14 jobs × 3 standstill points, `standstill.py`).
* Consequence: the vendor computes lengths from an in-flight encoder read, so its real pre-roll and
  run-out vary between 640 and 1200 counts instead of 850 (commanded overrun 661–1164). It works only
  because 850 is generous. **Replaying recorded lengths from a different start position walks the
  carriage off**, which caused the 14:47 incident.

**Rule for OpenDTF:** keep a commanded step counter S (0 after the home seek, + steps away, − steps home).
Compute every move as `STEPS = floor(1.8829 × |T − S/1.8829|)` = `|round(T×1.8829) − S|`, then update S
exactly. Before each move, latch the encoder at standstill and require `|enc − S/1.8829| ≤ 25`; otherwise
abort and seek home.

### 4.4 Parking (14/14)

After the last pass's zero feed: about 0.45 s, then disarm (§7), then wait until the carriage is at rest.

```
fast:  STEPS = floor(1.8829 × (p − 142))   tab 850  div 28 075 867  home-ward
slow:  STEPS = floor(1.8829 × p)           tab 50   div 1 817 292 157 home-ward   ; p re-latched at rest
```

---------------------------------------------------------------------------------------------------

## 5. Y feed per pass: 85/85 exact

The feed happens **after the pass completes** (410e=05) and before the next arm. It runs while the
carriage decelerates and turns, and the next arm waits for `0x40A0 == 0x09`.

```
R_k   = base(n_k) − base(n_first),  base(n) = 40 n + D[n mod 8],  D = [0,4,7,1,3,5,2,6]
c     = 286.65 × 25.4 / 1440 = 5.0561875 steps per 1/1440-in row
FEED_k = 2 × ( floor(c × R_{k+1} / 2) − floor(c × R_k / 2) )      ; feed after printed pass k
YTAB  = min(FEED/2, 600)          (0x4080)
YDIV  = floor(1135807.6 × sqrt(2 × YTAB))  (0x408C)   ; 11/11 distinct (FEED, YTAB, YDIV) triples match
0x40A1 = 0x1A
```

* Feeds are always even, and rounding is cumulative from the **first printed pass** (anchoring at n = 0
  gives only 59/85).
* **Skipped (empty) passes get no arm, no move and no feed of their own.** The feed after printed pass k
  goes straight to the next printed pass in one move (t09: 1840 for n 24→33; t10: 1616 and 1618 for
  1→9→17). If skipping leaves two consecutive printed passes with the same direction, a positioning
  move (§4.2) is inserted.
* **No feed before the first printed pass.** The leading empty passes are not fed, so the film must
  already be at the start position. The feed after the last pass is a zero-length feed block.
* Busy: `0x40A0` = 0x00 while feeding, 0x08 at the end, and **0x09 when idle**. 0x07 is seen before the
  feed motor's first use in a job.

---------------------------------------------------------------------------------------------------

## 6. Pass data (EP 0x01) flow

* Buffers are uploaded **in pass order, up to 4 passes ahead**. Buffers 0–3 (or all of them, if fewer)
  are sent before the first arm, either right after the first seek or during the 5 s pause. Buffer
  i ≥ 4 is sent after pass i−4 completes (right after its feed is started). Checked on all 99 buffers
  (`dataflow.py`).
* Each arm consumes the next `W × 720` bytes of the FIFO, so the order of buffers must match the order
  of arms.
* Counters (u32, in 16-bit words): `0x4040` = words received since the job reset (+W×360 per upload,
  read before and after each upload); `0x4144` = words consumed by completed passes (exactly
  Σ W×360); `0x4044` = head-board read pointer (≈ 0x4144 + ~4.5 k words).

---------------------------------------------------------------------------------------------------

## 7. Job end (verbatim order, all 14 jobs)

```
last pass: ... 410e==05, R 4138, zero feed, R 4144, 4120../4150.. rewrite
~0.45 s (40a0 polled == 09)
R 40e0 ; W 40e0=20 ; R 40e0 ; W 40e0=00          ; head drive off (bit 4, then bit 5)
R 400a ; W 400a=52                               ; fire enable off
W 40e0=00 (x2, RMW) ; W 4060..406f = 0x7FFFFFFF
wait at rest ; R 4a0c==00, R 4a0e==00, R 40c0 (=38)
park fast (§4.4) ; wait at rest ; park slow
W 40e0=00 / 400a=52 again ; W 4060..406f
W 4008=51 ; W 4108=88                            ; job end
R 4a0f ; W 4a0f=20 ; W 4078=9e, 407b=05, 4079=3c, 407a=00   ; cap/maintenance config back
--- bookkeeping, NOT needed for printing ---
40d0–40d6 command block + 40 960 reads / 8 192 writes in 0x5000+  (flash page rewrite: job counters)
W 40c0=3a ; seek home with length 3350 (c4/c1/c0)
```

**Safe to omit for a minimal print:** the flash rewrite (0x40D0–0x40D6 and the 0x5000 window), which
**must not** be replicated because it writes persistent storage. Also safe to omit: the duplicate
RMW rewrites of 400a/40e0, the 4040/4044 double reads, the `R 4009`/`R 413c` reads and the final 3350
seek (it can be replaced by a normal seek home).

**Keep:** head drive off (40e0 → 20 → 00), fire off (400a=52) and the park. Keep the 4a0f/4078 block
too until its meaning is known, because it is probably the capping set-up that protects the nozzles.

---------------------------------------------------------------------------------------------------

## 8. Minimal one-pass print of our own data (computed values only)

Example: a single small K dot at image (0,0), printed as a HOME-WARD pass (n odd). The raster model
gives X0 = 0, X1 = 21 (E = 5), W = 584 and a 420 480-byte buffer. For an AWAY pass use n even and
swap the formulas.

```
FIRE_START = X1 + 3550 = 3571           ; 0x4130
W          = 584                        ; 0x4134
T_pre      = FIRE_START + 850 = 4421    ; pre-roll point (positioning target)
T_post     = (FIRE_START − W) − 850 = 2137
```

Steps (S = commanded step counter, K = 1.8829):

1. Pre-checks: start-up done, `0x400D==0x60`, `0x40D6==0`, `0x400F` bit 0 set, `0x40A0==0x09`.
   Latch the position and require −15 ≤ p ≤ 15.
2. Job start exactly as in §2, including both home seeks. Set S=0 after the second seek
   (`0x400F` reads 0x12/0x13).
3. Upload the buffer (EP 0x01, one transfer, 420 480 B) before arming. Check that 0x4040 increases by
   W×360 = 210 240.
4. Fire enables (end of §2): 4060–406F, 400a=72, 40e0=10→30.
5. Positioning: STEPS = round(T_pre×K) − S = round(4421×1.8829) − 0 = **8324**, AWAY, tab 1600,
   div 38 519 772. S = 8324. Wait for 400F bit 0 and then for the encoder to be at rest (two latched reads
   ≥20 ms apart, equal). Require |enc − 4421| ≤ 25.
6. Arm (§3 steps 3–8): 410b=00, 4130=3571, 4134=584, wait 40a0==09, R 40a2==03,
   410b=00/01/00, R 410e==06.
7. Print move: STEPS = S − round(T_post×K) = 8324 − 4024 = **4300**, HOME-WARD, tab 1600,
   div 16 058 228. S = 4024.
8. Poll 410e until 0x05 (timeout of about 2 s). Then **require R 4138 == W−1 = 583** and 0x4144 = 210 240.
9. Zero feed block (or omit it; it only ends the vendor's Y sequence).
10. Disarm (§7: 40e0 30→20→00, 400a=52). Wait for 400F bit 0 and the carriage at rest; check the encoder
    against S/K.
11. Park: fast STEPS = S − round(142×K) = 4024 − 267 = **3757** (tab 850); wait at rest; slow STEPS = S
    = **267** (tab 50). S = 0. Expect the encoder to read −15…+15.
12. Job end: 4008=51, 4108=88, 4a0f=20 + 4078 block. Skip the flash bookkeeping.

**Abort path** (on any failed check or timeout): write 410b=DIR (no arm), 40e0=20 then 00, 400a=52,
wait for 400F bit 0, then seek home (c4/c1/c0, length 0x7FFFFFFF, tab 400, div 85 667 973). Never send
a move unless 400F bit 0 is set. Keep every target in 0 ≤ T ≤ 7000 counts; the widest vendor job
reached 6980 (commanded), and 10 800 was seen only during the nozzle check.

---------------------------------------------------------------------------------------------------

## 9. Proven vs hypothesised

| Claim | Status |
|---|---|
| 0x4134 = W; R 0x4138 = W−1 | proven, 99/99 |
| 0x4130 = X0+2976 (away) / X1+3550 (home-ward); n parity = direction = 0x410B bit 4 | proven, 99/99 |
| 1 count = 1 column (slope 1) | proven within the capture; physical 720 counts/in unmeasured |
| print-move STEPS formula (850 overrun, K = 1.8829, floor) | 98/99 (miss explained by read choice) |
| positioning formula | 16/16 |
| parking formulas (142, then 0) | 14/14 |
| moves are relative to the commanded end, executed in full | proven: Σsteps = 0±7 in 14/14; standstill encoder vs commanded ≤17 counts |
| feed formula (286.65 steps/mm, cumulative, even, anchored at the first printed pass) | 85/85 + 14/14 zero last feeds |
| YTAB/YDIV formula | 11/11 distinct triples |
| 4-pass upload look-ahead | 99/99 buffers |
| head-board constants (0x412C, 0x4128, 0x4120–7, 0x4150–B, 0x4160) | constant in 15/15 jobs (incl. nozzle check); meaning unknown |
| 0x410E codes, 0x410B bit meanings, 0x40E0/0x400A as head drive/fire enables | hypothesis (consistent ordering only) |
| 0x4A0F/0x4078 block = capping config; 0x40D0–6 + 0x5000 = flash bookkeeping | hypothesis |

## 10. Open questions

1. Whether the 5 s pause after `410b=de` is required (head warm-up?) or can be shortened. Keep it.
2. The meaning of the bit-6 pulses (`410b=5e/1e`, `4108=0c`, `4134=1`) and of 0x401E=02/00. They are
   replicated verbatim.
3. What happens if a move is issued while 0x400F bit 0 is clear (queued or rejected?). Never do it.
4. The physical X scale (counts/in) and the X origin on the film (x = 0 at count ~2982): print two dots
   720 columns apart to confirm 25.4 mm.
5. The vendor's 286.65 steps/mm vs the "Y gear rate 285.8" in the settings file. A settings-dependent
   correction factor is possible.
6. The E constant (X1 padding) is still only known for widths 360 and 2559 (raster model). Any E works
   for our own data, as long as 0x4130/0x4134 are derived from the same X1 and W.
7. Failure behaviour: what 0x410E shows if the window is never crossed, and how to clear an armed pass
   (presumably by toggling 0x410B without bit 0 and by `4108=88`). This was not captured.

## Scripts

| File | Purpose |
|---|---|
| `ops.py` | Parses the pcap into a (t, W/R/D, addr, value) op list, cached next to the pcap |
| `sem.py` | Semantic timeline (multi-byte regs, XMOVE/YFEED, POS): `python3 sem.py 13:25:21 13:25:32` |
| `dump.py`, `status_trace.py` | Raw and status value-change timelines |
| `passes.py` | Job windows, pass geometry (via raster_model) joined with arm/4130/4134/move/feed → `passes.json` |
| `motion_fit.py`, `fit_steps.py`, `targets.py`, `standstill.py` | X move analyses (→ `moves.json`) |
| `feed_fit.py` | Y feed model search |
| `dataflow.py`, `check_400f.py`, `consts.py` | Upload look-ahead, status preconditions, constant registers |
| `recheck_raster.py` | Raster model on the full job windows, without the pass cutoff |
| `verify.py` | Checks every formula in this spec against all 14 jobs |

## 11. Live findings (2026-12-18, first runs of `opendtf print-block`)

* **0x4008 must go back to 0x11.** Every vendor job reset is `4008=51` then `4008=11` (plus an
  `4008=11` heartbeat every ~90 ms). Writing only 0x51 left the data input in reset: the board
  counted 0 words. Fixed; the upload then counted 332 280/332 280.
* **Seek home (c4/c1/c0) does not travel.** The vendor issues it only with the carriage at home
  (counts 2..6, 56/56). Sent at count 4 769 it did nothing. Never use it to return the carriage;
  OpenDTF refuses it unless the carriage is within ±15 counts of home.
* **Arm returned 0x02 instead of 0x06** when the second (full) seek after the head set-up was
  skipped. Hypothesis: `410b=de` clears a reference flag that the full seek at home restores.
  The sequence now does both seeks where the vendor does.
* **Arm read 0x0E** once the second seek was added: 0x06 plus bit 3. Bit 3 appears 6× mid-pass in
  vendor jobs that completed normally (0x0C → 0x04 → 0x00 → 0x05), so it is treated as transient; the
  arm check is now `410e & 7 == 6`.
* **Position latch must be exactly `4108=00` then `4108=08`.** A read-modify-write latch kept
  bits 7/2 set (0x88 after the job reset, 0x0C after the head set-up pulses). With those bits set,
  the head fired the whole armed pass immediately (traced: 922 columns done with the carriage at
  4700, window 3910..2987, so every column landed at one X). With the vendor-exact latch, the trace
  shows 410e=0x04 and 0 columns until count 3908, then columns fired = 3910 − position (±2) down to
  2981, then 0x05. The bit-3 flag (0x0C) appears mid-pass exactly as in the vendor capture.
* **Safety stop (2026-12-18):** putting a hand inside tripped the printer's safety sensor during a
  job. The board then refused the next move and latched `0x400F` = 0x37 (bits 0x20 | 0x04 on top of
  0x13) and `0x400D` = 0x75 (normal 0x60). Never seen in the vendor capture. The job reset
  (`4008=51/11`, `4108=88`) does NOT clear it; a power cycle does (to be confirmed). Jobs now refuse to
  start while `0x400F & 0x24 != 0`.
* **Capping (confirmed 2026-12-18):** after the slow park to ~0 and the job end (`4008=51/11`,
  `4108=88`, `4a0f=20`, `4078..7b`), the vendor writes `400b=c0`, `40c0=3a` (X motor released) and a
  seek of length 3350 (tab 400, div 85 667 973, `400b=c4/c1/c0`, *without* `40c0=38`). The carriage
  does not travel; the user saw a gap at the cap before and the head **capped** after
  (`opendtf cap`). Every OpenDTF job now ends with this step.

## 12. INCIDENT 2026-12-18: cap pump left running, waste tank overflowed

`0x401E` bit 1 is the cap pump (MAINT_SPEC). The job start writes `401E=02` for the ~5 s pause and
`401E=00` after it. Three nozzle-check attempts aborted DURING the pause (upload-count check), and
the abort path never wrote `401E=00`: the pump kept drawing ink through the capped head into the
waste tank until the ink-low alarms fired and the waste tank overflowed. The user powered the
printer off.

Fixes: `Printer::pump_off()` runs first in `abort()`, in `disarm()`, at the start of every job, after
every job (success or error), before and after the start-up replay (which has no 401E writes), and
in `Drop for Printer`, so any dropped connection (including panics) switches it off. The job-start
pump time is measured and limited to 8 s. Rule: **any code that turns the pump on must guarantee
it off on every path.**


## 13. Live results, 2026-12-19

- **The board keeps uploaded pass data across park and cap.** Pausing a job for more than 60 s parked and capped the head. Resume then uncapped, re-armed (`410E&7 == 6`) and printed the remaining passes with no defect at the pause line.
- **Short pause:** about 10 s, carriage resting past the window. No visible line at resume.
- **Cancel** at a pass boundary and during the job-start pump window: the pump stopped within about 0.5 s, the carriage returned home, and the head capped.
- **Carriage travel:** stepped out to 13,816 counts with `0x400F` = 0x19 (clear) at every step. `max_travel` = 13,786 is saved, so a full 13" print (13,775) is allowed.
- **Jog (5 / 50 mm) and Home & cap:** the tray lowers first, moves are the right size, and the cap seals with no gap.
