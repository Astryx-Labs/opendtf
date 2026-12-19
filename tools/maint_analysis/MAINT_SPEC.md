# Maintenance spec: head cleaning and nozzle check (capture 005, analysis only)

Source: capture 005 (`u.pcap`, USBPcap, device 4), 13:35:08–13:36:30 local time. Nothing here was taken
from a vendor binary, and nothing talked to USB. Every number marked *proven* is checked by
`verify_maint.py` in this directory (`PYTHONDONTWRITEBYTECODE=1 python3 verify_maint.py` → `ALL PASS`).
Notation follows `../pass_analysis/PASS_SPEC.md`: `W a=v` write, `R a` read, `R a==v` poll, K = 1.8829
X steps per encoder count, "count" = latched `0x417C` value, S = commanded X step counter.

Time windows:

| Window | What |
|---|---|
| 13:35:08.31–13:35:10.05 | Manual "Move Y" from the panel/UI (continuous feed, then stopped). Not part of either operation |
| 13:35:26.40–13:35:41.20 | **Nozzle check**: a normal one-pass print job (panel "Print 100.00%"), then capping |
| 13:35:46.74–13:36:24.14 | **Head clean** (panel "Clean..." 12.5 % … 100 %, then "Move Tray" while capping) |

Timestamp note: `ops.clk()` prints `HH:MM:SS.000` for times whose fraction rounds up to 1.000, so
"13:36:05.000" in `sem.py`/`trace.py` output is really 13:36:06.000. There is no clock jump in the capture.

---------------------------------------------------------------------------------------------------

## 0. Corrections to PASS_SPEC / PROTOCOL (important for safety)

1. **`0x400B` with bit 7 set (`c4/c1/c0`, `c6/c3/c2`) does not move the carriage. It drives the
   maintenance station ("tray": the cap lift that also carries the wiper).** Proven: in 58/58 such
   triggers in the capture the X encoder did not change (≤ 10 counts of settling from a preceding X move).
   The vendor panel shows "Move Tray" for them. The "seek home" of PASS_SPEC §2/§4 is a tray move. This
   is why the live test "seek home at count 4 769 did nothing" (PASS_SPEC §11): the tray moved, the
   carriage did not.
2. **`0x40C0` bit 1 is the tray direction**, not an X-motor enable (V1 calls 0x40C0 `MOTOR_0_CTRL`,
   and V2 lists the "Moto0" cap positions 1550/3350/4000, which are exactly the tray lengths seen here):
   * `40C0 = 0x3A`: tray moves **up** (away from its sensor, toward the head) by exactly `0x4054` steps.
     The move ends by length: `0x400F` 0x10 → 0x18 → **0x19**. Afterwards `0x4A0C` bit 1 = 1.
   * `40C0 = 0x38`: tray moves **down** toward its home sensor and **stops at the sensor**:
     `0x400F` 0x10 → 0x12 → **0x13**, and afterwards `0x4A0C` = 0x00. If the length runs out first it
     ends 0x19 with `0x4A0C` bit 1 still 1 (the 1450-step partial lower at every job start).
   * X moves work with either value: the wipe sweep at 13:35:55.329 ran with `40C0 = 0x3A`.
3. **`0x400F` = 0x12/0x13 means "tray stopped on its sensor"**, not "carriage at home".
4. **`0x4A0C` bit 1 = tray is off its home sensor** (0x02 = raised, 0x00 = at home). It agrees with the
   bookkeeping below after every tray move in the capture.
5. **The tray shares the X profile registers** `0x4050` (tab), `0x4054` (length) and `0x405C` (divider).
   A tray move leaves its length in `0x4054`. Always write all three immediately before every trigger.
6. `0x400B` bit 1 in a tray trigger is only the leftover X direction (the vendor does a read-modify-write
   `400B = R | 0x80`). `c4` and `c6` behave identically: `38+c4` and `38+c6` both go down to the sensor,
   and `3A+c4` and `3A+c6` both go up by the length.

Tray position bookkeeping (steps above the sensor; up = `3A`, sensor stop = 0) is consistent over the
whole capture (`verify_maint.py` §3):

| Height (steps) | Used for | Evidence |
|---|---|---|
| 0 | home (sensor), cap fully open | every `38` seek ends here |
| 1550 | **wipe height** (wiper blade reaches the nozzle plate, cap does not) | clean 13:35:54; V2 "1550" |
| 1900 | job start: 3350 − 1450, held during the 5 s pump + `410B=DE` block | 16/16 jobs incl. nozzle check |
| 2000 | clean phase 5: held during the 8 s pump + `410B=DE` block | clean 13:36:05 |
| 3350 | **capped** (park). 3349 at the end of the clean | every job end; V2 "3350" |
| 4000 | listed in V2, never used in this capture | — |

---------------------------------------------------------------------------------------------------

## 1. Register glossary (maintenance)

| Register | Values seen | Meaning | Status |
|---|---|---|---|
| `0x400B` bit 7 | `c0`→`c4`→`c1`→`c0` | tray trigger (load, strobe, release) | proven (58/58, X never moves) |
| `0x40C0` | `0x38` / `0x3A` | tray direction: down-to-sensor / up-by-length | proven (direction and end codes) |
| `0x4050/54/5C` | tab 400, div 85 667 973 | tray profile (same as the X slow profile) | proven |
| `0x400F` | 0x10 / 0x18 / 0x19 / 0x12 / 0x13 | busy / decel / done by length / at sensor / done at sensor | proven |
| `0x4A0C` | 0x02 / 0x00 | bit 1 = tray off its sensor | proven |
| `0x4A0E` | 0x00 always | read next to `4A0C` before/after tray moves | unknown (second sensor?) |
| `0x401E` (+`0x401F`=0) | `02` on / `00` off | **pump** (suction/waste). Host-timed, no status | strong hypothesis (timing matches V2 step times) |
| `0x4A0F` bit 5 + `0x4078–0x407B` | idle `20` + `9e 3c 00 05` (u32 0x05003C9E); `00` + zeros while a job, the clean or a manual move runs | V1 names 0x4074–0x407B "Z motor" (`GEAR/TABLEN/RUN_LEN/DIVIDEND`). 0x05003C9E = 83.9 M is the size of a motor divider (cf. X slow 85.7 M). Probably a motor the firmware runs at idle (white-ink circulation/stirring?) that the host stops during operations | hypothesis |
| `0x410B = DE` … `5E/1E` pulses, with `0x4128`, `0x412C` | 5 s at job start, 8 s in the clean | head "MIC" mode: V1 names 0x4128 `HB_MIC_SIG_DIV`. Fire enables (`400A`, `40E0`) stay off, no EP 0x01 data, `0x410F` bit 0 reads 0 throughout. Probably meniscus micro-vibration, not ejection | hypothesis |
| `0x4128` | job 0xBEBC (48 828) / clean 0x7F28 (32 552) | MIC signal divider (ratio exactly 1.5) | value proven, meaning hypothesis |
| `0x412C` | job 0x007DFFCE / clean 0x0019FFCE | MIC parameter (byte 2: 125 vs 25) | value proven, meaning unknown |
| `0x4AE0` | `00` before every X move | unknown; replicate | proven (ordering) |
| `0x40D0–0x40D6`, `0x5000–0x5FFF` | see §5 | on-board flash read/program | **do not replicate** |

---------------------------------------------------------------------------------------------------

## 2. Head cleaning (op 0x0C), verbatim order with phases

Preconditions observed: carriage at count 4 (home, over the cap), tray capped (3350), `400F=19`,
`40A0=09`, `400D=60`, `410F=3B`. No new registers beyond §1 appear: no 0x4A0x writes other than
`4A0F`, no `0x40C1`, no 0x41C0 head-board traffic and no EP 0x01 data.

Panel percentages (proven, `panel.py`): the host writes the next step's percentage just *before* it
starts that step.

| % (panel time) | Phase | Tray | Carriage | Duration |
|---|---|---|---|---|
| 12.5 (46.805) | 1 pump pulse, capped | 3350 | 4 | 0.333 s |
| 25 (47.362) | 2 stop Z/circulation block, soak | 3350 | 4 | 4.08 s idle |
| 37.5 (51.474) | 3 uncap, wipe, return | 0 → 1550 → 0 | 4 → 1572 → 3414 → −11 | 8.8 s |
| 50 (00.569) / 62.5 (00.836) | 4 pump, cap open (drain) | 0 | −7 | 4.104 s |
| 75 (04.909) | 5 tray to 2000, pump + head MIC block | 2000 | −7 | 0.9 s + 8.044 s |
| 87.5 (14.145) | 6 tray down, pump (drain) | 0 | −7 | 0.9 s + 6.043 s |
| 100 (21.227) | 7 restore Z block, flash, cap | 0 → 3349 | −7 | 1.3 s |

Pump on-times 0.333 / 4.104 / 8.044 / 6.043 s are 300 / 4000 / 8000 / 6000 ms plus USB latency, which
matches V2's `[PARAMS_CLEAR2]` "step timings 300–8000". The soak in phase 2 is also ≈ 4 000 ms.

### Phase 1: pump pulse, head capped (13:35:46.95)
```
R 401f ; W 401e=02, 401f=00                ; pump on
~0.333 s (idle polling only)
R 401e (=02), R 401f ; W 401e=00, 401f=00  ; pump off
```
### Phase 2: stop the idle motor, soak (13:35:47.33)
```
R 4a0f (=20) ; W 4a0f=00 ; W 4078=00, 407b=00, 4079=00, 407a=00
~4.08 s idle (cap still sealed)
```
### Phase 3: uncap, wipe, return (13:35:51.42 – 13:36:00.32)
```
R 4a0c (=02), R 4a0e (=00), R 40c0 (=3a), R 4a0c
TRAY DOWN TO SENSOR: 4054=0x7FFFFFFF, 4050=400, 405c=85667973 ; R 400b ; W 400b=c0 ; R 400b ;
    (profile again) ; W 40c0=38 ; W 400b=c4,c1,c0 ; 400f 10→12→13 after 1.33 s (≈3350 steps)
R 4a0c==00, R 4a0e==00, R 40c0 (=38)
X TO WIPE START: R 400b ; W 400b=40 ; R 400b ; W 4ae0=00 ; tab 400, div 85667973, len 2935 ;
    W 400b=46,43,42 (AWAY) ; 400f→19 after 1.21 s ; encoder 1572
TRAY UP TO WIPE HEIGHT: len 1550, R 400b (=42) ; W 400b=c2 ; R ; (profile) ; W 40c0=3a ;
    W 400b=c6,c3,c2 ; 400f 10→18→19 after 0.75 s
WIPE SWEEP: R POS (=1572) ; W 400b=42 ; R ; W 4ae0=00 ; tab 400, div 85667973, len 3470 ;
    W 400b=46,43,42 (AWAY) ; 400f→19 after 1.43 s ; encoder 3414
(panel "Move Tray") R 4a0c (=02), R 4a0e, R 40c0 (=3a), R 4a0c
TRAY DOWN TO SENSOR: len 0x7FFFFFFF ; W 400b=c2 ; W 40c0=38 ; W 400b=c6,c3,c2 ; 400f→12→13 after 0.74 s
R 4a0c==00, R 4a0e==00, R 40c0 (=38)
X HOME: W 400b=42 ; R ; W 4ae0=00 ; tab 400, div 85667973, len 6428 = floor(1.8829 × 3414) ;
    W 400b=44,41,40 (HOME-WARD) ; 400f→19 after 2.40 s ; encoder −11, settles at −7
```
X distances (proven): 2935 = floor(K × 1559) and 3470 = floor(K × 1843), with 1559 counts = 55.0 mm and
1843 counts = 65.0 mm at 720 counts/in. V2 lists "carriage wipe/blow positions 55/118"; 55 matches the
wipe start, but 118 does not match the sweep end (3414 counts ≈ 120.4 mm). The wipe is a single slow
AWAY sweep (tab 400, the slow seek profile) from count ≈1563 to ≈3406 commanded, with the tray at
1550. The wiper is lowered *before* the carriage returns, so the return is not a wipe. Whether the
lengths are fixed or position-derived cannot be told from one clean.

### Phase 4: drain, cap open (13:36:00.64)
```
R 401e (=00) ; W 401e=02, 401f=00 ; 4.104 s ; R 401e (=02), R 401f ; W 401e=00, 401f=00
```
### Phase 5: tray to 2000, pump + head MIC block (13:36:05.10 – 13:36:14.05)
```
TRAY UP 2000: len 2000, R 400b (=40) ; W 400b=c0 ; R ; (profile) ; W 40c0=3a ; W 400b=c4,c1,c0 ;
    400f→18→19 after 0.89 s
R 401e (=00) ; W 401e=02, 401f=00                                   ; pump on (13:36:06.000)
W 412c..2f=0x0019FFCE ; W 4120..21=0x6234, 4124..25=0x0024, 4126..27=0x0024 ;
W 4150..415b = 87 f9 23 ff 00 52 00 81 00 53 00 80 ; W 4160=0xFFFF ; W 4128..2b=0x00007F28 ;
W 4130=0 ; W 4134=1 ; R 410b (=10) ; W 410b=10 ; R 410b ; W 410b=10 ; W 410b=de
8.04 s idle (410f reads 0x1a: bit 0 clear)
R 410b (=de) ; W 4134=1 ; W 410b=5e, 5e ; W 4108=0c ; W 410b=1e
R 401e (=02), R 401f ; W 401e=00, 401f=00                            ; pump off (13:36:14.044)
R 410b (=1e) ; W 4134=1 ; W 410b=1e, 5e ; W 4108=0c ; W 410b=1e
```
This is the same block as the job start (PASS_SPEC §2: tray partly lowered to 1900, pump on, head
constants, `410B=DE`, 5 s, pulses, pump off), with a longer time, a tray 100 steps higher, and different
`0x4128`/`0x412C`.
### Phase 6: tray down, drain (13:36:14.18)
```
TRAY DOWN: len 1999, R 400b ; W 400b=c0 ; R 40c0 (=3a) ; W 40c0=38 ; W 400b=c4,c1,c0 ;
    400f→12→13 after 0.91 s (stopped on the sensor before the length ran out)
R 401e (=00) ; W 401e=02, 401f=00 ; 6.043 s ; R 401e, 401f ; W 401e=00, 401f=00
```
### Phase 7: restore and cap (13:36:21.6 – 13:36:24.1)
```
R 4a0f (=00) ; W 4a0f=20 ; W 4078=9e, 407b=05, 4079=3c, 407a=00
--- flash bookkeeping 21.647–21.855 (§5) — DO NOT REPLICATE ---
CAP: len 3349 ; R 400b (=c0) ; W 400b=c0 ; R 40c0 (=38) ; W 40c0=3a ; W 400b=c4,c1,c0 ;
    400f→18→19 after 1.33 s   (panel "Move Tray")
```

### Is the head capped during suction?
* **Phase 1 (0.33 s): yes.** The tray is at 3350, the height used for parking, with the carriage at
  count 4. A 4 s soak follows before the cap opens. This is the only pump period at full cap height.
* **Phases 4 and 6 (4 s, 6 s): no.** The tray is at its sensor (fully down), so these empty the cap.
* **Phase 5 (8 s): unknown.** The tray is at 2000 of 3350. The job start uses the same procedure at 1900
  before every print, which suggests "near the head but not sealed" (spit/drain height). A sealed
  2000 would make it the main suction. **The USB capture cannot settle this.** A safe physical check:
  raise the tray to 1900 and to 2000 with the carriage at home, no pump, and look at the cap.

---------------------------------------------------------------------------------------------------

## 3. Nozzle check (op 0x0B)

### 3.1 Framing: an ordinary one-pass job (all formulas from PASS_SPEC hold exactly)
```
13:35:26.40  flash READ block (40d0=01 ×8, 0x5000 reads only)       ; skip (§5)
13:35:26.58  job start exactly as PASS_SPEC §2:
             4008=51, 4108=88, 4a0f=00 + 4078..7b=0, tray down 1450 (→1900),
             buffer upload (3 URBs: 2 MiB + 2 MiB + 759 296 B = 4 953 600 B = 6880 × 720),
             pump on + head constants (job values 412C=0x007DFFCE, 4128=0xBEBC) + 410B=DE, 5.03 s,
             pulses, pump off, tray down to sensor (0x13, 4A0C=0), fire enables
13:35:33.95  positioning AWAY  T = 2976 − 850 = 2126 : 3991 = floor(K × (2126 − 6))
13:35:34.48  arm: 410b=10, 4130=2976 (X0=0), 4134=6880, R 40a0 (=07, accepted), R 40a2==03, arm → 410e=06
13:35:34.48  print move AWAY T = 2976 + 6880 + 850 = 10706 : 16305 = floor(K × (10706 − 2046))
             410e 04/00… → 05 after 0.56 s ; R 4138 = 6879 = W − 1
13:35:35.05  zero feed block (no film feed before or after the pattern)
13:35:35.16  disarm (40e0 30→20→00, 400a=52)
13:35:35.39  park fast HOME-WARD 20067 = floor(K × (10800 − 142)) ; park slow 231 = floor(K × 123)
13:35:38.15  job end 4008=51, 4108=88 ; flash READ+PROGRAM (§5) ; 4a0f=20 + 4078 block
13:35:39.83  cap: tray up 3350 (40c0=3a, c4/c1/c0)
```
Note that `0x40A0` read **0x07** at the arm (left over from the manual Move Y that was stopped) and the
vendor armed anyway, so accept `40A0 ∈ {0x07, 0x09}` there.

### 3.2 Why the carriage went to 10 800
There is nothing special about it: the pattern is one AWAY pass whose buffer is **6880 columns** wide
(six colour blocks side by side), so the fire window is [2976, 9856] counts and the standard 850-count
run-out gives T = 10 706. The vendor computed the length from an in-flight encoder read (2046, while
the commanded position was ≈2126), so its commanded end was ≈10 785 counts, and the encoder settled at
10 800 (+15, the usual AWAY lag). The far-end stop sensor (13 001–13 966) was ≥ 2 200 counts away.

### 3.3 Pattern (decoded with `raster_model.decode_bits`, placed with n = 0, X0 = 0)
* **One pass, AWAY (n = 0), all 6 head rows, all 180 nozzles of each row** (q 0–179, including the
  white rows' and colour rows' normally unused halves). No Y feed. Every dot is **large** (both plane
  bits), except 1 440 bits on the one-column lines that `decode_bits` attributes to a neighbouring
  nozzle (a decoder edge case, not a pattern feature).
* Film coordinates: x in 720-dpi columns from the job's x = 0 (count ≈2982); a dot of head row r at
  image column x fires at encoder count `x + o[r] + 2976` (o = K 0, C 64, M 249, Wa 498, Y 313, Wb 562).
* **Six blocks, 1023 columns wide, pitch 1051 (28-column gaps)**, left to right on the film:

| Row | Wb | Wa | Y | M | C | K |
|---|---|---|---|---|---|---|
| block start s (image x) | 12 | 1063 | 2114 | 3165 | 4216 | 5267 |
| buffer columns | 574–1596 | 1561–2583 | 2427–3449 | 3414–4436 | 4280–5302 | 5267–6289 |

* Inside every block, for each nozzle q of that row (k = q mod 10):
  * **label bar** x ∈ [s, s+56], all nozzles, with the ink's letter cut out (rotated: nozzles ≈ 71–113,
    columns s+11 … s+45; "K", "C", "M", "Y", and two different glyphs for the white rows);
  * **staircase**: nozzle q fires one dash x ∈ [s+57+85k, s+141+85k] (85 columns). Nozzles with k = 0
    therefore extend the label bar to s+141. Ten steps cover [s+57, s+906]; every 10th nozzle is in
    the same step, so a missing nozzle shows as a gap in one dash;
  * **four one-column vertical lines** at x = s+935, s+964, s+993, s+1022 (29 apart), all 180 nozzles.
* Overall size: 6278 × 180 nozzle rows (8-row pitch at 1440 dpi) ≈ **221.5 mm × 25.4 mm**.

`nozzle_check.py` prints the per-nozzle runs (and `--glyph` renders the labels).

---------------------------------------------------------------------------------------------------

## 4. Safety

* **Carriage positions reached (encoder):** nozzle check −3 … 10 800; clean −11 … 3 414. Tray moves never
  change the X encoder. No move came near the far end (13 001–13 966): the closest was 10 800, about
  2 200 counts (≈ 78 mm) short.
* **Interlocks the vendor follows (all 150 X moves and all 21 tray-up moves in the capture,
  `verify_maint.py` §9):**
  * X moves only with the tray at its sensor (`4A0C` bit 1 = 0), **except the wipe sweep** (tray at 1550,
    X from ≈1563 to ≈3406 commanded).
  * Tray **up** moves start only from the sensor (a `38` stop earlier in the same sequence), and only with
    the carriage at home (|count| ≤ 11), except the wipe raise at count 1572.
  * Every trigger waits for `0x400F` bit 0. Tray moves are bracketed by `R 4A0C, 4A0E, 40C0`.
* **Crash hazards specific to maintenance:** an X move with the tray raised drags the head across the
  cap/wiper. The tray reuses `0x4054`, so a stale tray length can turn into an X length. Lowering is safe
  in any state because it stops at the sensor.
* **What is polled around the pump:** nothing pump-specific. There is no pump status register. The vendor
  reads `401E/401F` before switching it on and again before switching it off. Before phases 1, 4 and 6 the
  carriage was at rest (`400F=19`, POS at home). The pump is purely host-timed: 0.333, 4.104, 8.044 and
  6.043 s, 19.5 s in total. **OpenDTF must time it itself and guarantee `401E=00` on every exit path.**
* The clean ends with a flash program (§5). Our implementation omits it.

---------------------------------------------------------------------------------------------------

## 5. Persistent storage (flag: never replicate)

`0x40D0` command block with `40D1..40D5 = ff 0f 00 {00,10,20,30} 1a` (four 4 KiB slots) and the
`0x5000–0x5FFF` window:
* `40D0=01`: **read** a slot into the window (then 4096 reads of 0x5000–0x5FFF). It is done ×8 before
  the nozzle check (13:35:26.407), and ×8 before each program.
* `40D0=1D`: **program** (4096 writes to the window first; then `40D6` busy = 0x11 for ≈ 90 ms → 0x00).
  Always issued twice (slots 0x10 and 0x30, a redundant pair), then read back.
* Seen after the nozzle check (13:35:38.167/.259), after the clean (13:36:21.675/.763), and after every
  job and at start-up (36 programs in the capture). This is on-board flash (job, clean and ink counters,
  most likely). **OpenDTF must not issue `40D0=1D` or write anything to 0x5000+.** The reads are also
  unnecessary.

---------------------------------------------------------------------------------------------------

## 6. Proposed computed implementations

### 6.1 Primitives (all moves computed, all checked)
State: `S` = X commanded steps (PASS_SPEC §4.3), `H` = tray height in steps (`None` = unknown).
* `tray_down()`: write `4050=400, 405C=85667973, 4054=3600` (bounded, not 0x7FFFFFFF; the 1999 move proves
  a finite length still stops on the sensor), `40C0=38`, `400B=c0, c4, c1, c0`. Wait for `400F` bit 0 (≤ 3 s).
  Require `400F==0x13` and `4A0C & 2 == 0`, else ABORT. Then `H = 0`. Allowed in any state.
* `tray_up(h)`: require `H == 0` and `4A0C & 2 == 0` (read just before); require X at rest with
  |enc| ≤ 15 (home), or `h == 1550` with the carriage at the wipe start (|enc − 1563| ≤ 25);
  require 0 < h ≤ 3350. Write the profile and `4054=h`, `40C0=3A`, trigger; wait for `400F==0x19` (≤ 2.5 s);
  require `4A0C & 2 != 0`. Then `H = h`.
* `x_move_to(T)`: PASS_SPEC §4.3 rule, plus require `H == 0` (or `H == 1550` and both ends within
  [1500, 3500] for the wipe). Write tab, length and divider every time (never rely on `0x4054`),
  then `400B = 40`, `4AE0=00`, `46/43/42` or `44/41/40`. Use the slow profile (400 / 85 667 973) for
  maintenance moves.
* `pump(ms)`: `401E=02, 401F=00`; sleep; `401E=00, 401F=00`; read back `401E==00`. `ms ≤ 8000`, at most
  20 s per operation. A guard object (or watchdog) switches the pump off on any error, Ctrl-C or USB fault.
* `idle_motor_stop()` / `idle_motor_restore()`: the `4A0F` + `4078–407B` blocks, verbatim (§1).

### 6.2 Normal clean (vendor-equivalent)
```
pre: start-up done, 400F & 0x24 == 0, 400D == 0x60, carriage at rest |enc| ≤ 15, S = 0;
     tray assumed capped (H = 3350 if 4A0C & 2 else 0)
1  pump(300)                                   ; capped (only if H == 3350)
2  idle_motor_stop(); sleep 4000
3  tray_down(); x_move_to(1563); tray_up(1550); x_move_to(3406); tray_down(); x_move_to(0)
   check: encoder at rest within ±25 of S/K at each stop
4  pump(4000)                                  ; drain, cap open
5  tray_up(2000); pump on; head MIC block (§2 phase 5, clean constants 412C=0x0019FFCE, 4128=0x7F28);
   sleep 8000; pulses; pump off
6  tray_down(); pump(6000)
7  idle_motor_restore(); tray_up(3350)          ; cap. No flash bookkeeping
```
Use the panel percentages from §2 if the display is driven.

### 6.3 Minimal "light clean"
* **L0, wipe only (no ink, the first thing to test):** `tray_down(); x_move_to(1563); tray_up(1550);
  x_move_to(3406); tray_down(); x_move_to(0); tray_up(3350)`. Max X 3406, tray ≤ 1550 with the carriage away.
* **L1, light (≈ 15 s, ≈ 25 % of the ink time of a normal clean):** phases 1–4 + cap: `pump(300)` capped,
  4 s soak, the L0 wipe, `pump(4000)` drain, `tray_up(3350)`. It skips the 8 s pump at 2000 and the 6 s
  drain. If the physical check in §2 shows that 2000 seals, phase 5 is the real suction, and a light clean
  should instead be phase 5 with a shorter pump (for example 3 s) followed by the 4 s drain.

### 6.4 Nozzle check
Use PASS_SPEC §8 with n = 0 (AWAY) and our own buffer built from §3.3. With X0 = 0 and the pattern's last
column 6289, choose X1 ≥ 6290 (6317 reproduces the vendor's W = 6880); `W = X1 − X0 + 563`, `4130 = 2976`,
`4134 = W`, `T_pre = 2126`, `T_post = 2976 + W + 850` (= 10 706). Check `R 4138 == W − 1`.
* **Limit:** PASS_SPEC's 0 ≤ T ≤ 7000 must be raised for this one operation. Allow T_post ≤ 10 706
  (vendor-proven) with an encoder check of ≤ 10 850 at rest; keep a global hard ceiling of 12 000, well
  short of 13 001. Or use a narrower pattern: with 40-column steps and 600-column blocks, W ≈ 4 300 and
  T_post ≈ 8 100.
* Then zero feed (optional), disarm, park (142 then 0), job end, `tray_up(3350)`. Skip the `40D0`
  read/program blocks.

---------------------------------------------------------------------------------------------------

## 7. Proven vs guessed

| Claim | Status |
|---|---|
| `400B` bit-7 triggers move the tray, never X | proven, 58/58 |
| `40C0` 0x3A = up by length, 0x38 = down to sensor; end codes 0x19 / 0x13; `4A0C` bit 1 | proven, all tray moves consistent |
| tray heights 0 / 1550 / 1900 / 2000 / 3350 | proven by bookkeeping; 1550/3350 also in V2 |
| clean phase order, pump on-times, X lengths, panel % mapping | proven (one clean in the capture) |
| `401E` bit 1 = pump | strong hypothesis (host-timed, V2 timings, cap/drain pattern) |
| cap sealed at 3350; open at 0 | 3350 = park height (user saw it capped); sealing at 1900/2000 unknown |
| wiper on the tray, active at 1550; wipe = single slow AWAY sweep 1563→3406 | strong hypothesis (geometry and V2 "1550") |
| `410B=DE` block = micro-vibration (non-firing) | hypothesis (fire enables off, V1 name `HB_MIC_SIG_DIV`) |
| `4A0F`/`4078–407B` = an idle-running motor (circulation?) | hypothesis (V1 "Z motor" names) |
| nozzle-check pattern layout | proven (decoded); glyph shapes are cosmetic |
| `40D0=1D` = flash program | strong hypothesis (busy 90 ms, write-then-readback, A/B slots) |
| whether the clean lengths are fixed (55/65 mm) or position-derived | open (one sample) |
| "strong clean" (tray 4000?) | not captured |

## Scripts

| File | Purpose |
|---|---|
| `panel.py` | Front-panel text from vendor request 0xEC: `python3 panel.py 13:35:40 13:36:30` |
| `trace.py` | Raw timeline with merged multi-byte registers and tray/X triggers annotated with `40C0` |
| `motor_cmds.py` | Every motor trigger in the capture: profile, `40C0`, POS before/after, `400F` end code, `4A0C` (`--c` = tray only) |
| `flash.py` | `40D0` command blocks with parameters, `40D6` busy time and 0x5000 traffic |
| `nozzle_check.py` | Decodes the nozzle-check buffer, prints per-nozzle runs; `--glyph` renders labels |
| `verify_maint.py` | Checks every proven number in this file |

All of them import `../pass_analysis/ops.py` (the capture path comes from `ops.PCAP` or `OPENDTF_PCAP`).
Run them with `PYTHONDONTWRITEBYTECODE=1`.
