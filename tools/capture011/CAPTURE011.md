# Capture 011: print speed High / Medium / Low (analysis only)

Source: `$OPENDTF_CAPTURES/011/usb-011-20261220-113419.pcap` (USBPcap, full payload, printer = USB device **20**),
`tap-21005/conn-1-20261220-113619.log` + `conn-1.c2s.bin` (Colorbox ↔ vendor driver), `tap-9100/conn-1..4` (the four
RIP jobs), `NOTES.txt`, `RUNSHEET.md`. Nothing here came from a vendor binary, and nothing here talked to USB. Every
claim marked *proven* is checked by `verify011.py`
(`OPENDTF_CAPTURES=… PYTHONDONTWRITEBYTECODE=1 python3 -I verify011.py` → **ALL PASS**, 32 checks, about 13 s; reading the
485 MB pcap over the share the first time adds up to ~20 s). Times are the PC clock (UTC−6). Notation as in `../pass_analysis/PASS_SPEC.md`: `W a=v` write, `R a`
read, K = 1.8829 X steps per encoder count, 1 count = 1 column (720 dpi).

| Fact | Value |
|---|---|
| Jobs on USB | 1 High 11:37:41.395–11:38:28.995 (47.600 s), 2 Medium 11:39:19.820–11:40:13.948 (54.128 s), 3 Low 11:40:41.832–11:41:46.364 (64.532 s), 4 High 11:42:16.367–11:43:02.630 (46.263 s) (proven 0.2, 5.1) |
| 9100 jobs | all four byte-identical, and identical to capture 009's job (layer A, 2559 × 855 px, feather 70, normal white) (proven 0.3, 0.4) |
| Direction | **all four jobs are Unidirectional**: every pass prints away from home and has a return move. The run sheet asked for Bidirection, so Colorbox was still on Unidirection, as in 009 bursts 4–6 (proven 2.1, 2.2) |
| What the speed changes | **two things only**: (1) the X divider of the print move (0x405C..5F), (2) the column offsets of four head rows in the raster. Everything else is the same write for write (proven 3.1–3.8, 4.1–4.4) |
| Print divider | High **16 058 228**, Medium **23 738 412**, Low **34 123 869** (table 1600 at every speed) |
| Row offsets (K C M Wa Y Wb) | High **[0, 64, 249, 498, 313, 562]**, Medium = Low **[0, 65, 249, 499, 315, 564]** |
| Pass period | High 0.72–0.75 s, Medium 0.87 s, Low 1.09 s (50 passes; +19 % and +48 % printing time) |

---------------------------------------------------------------------------------------------------

## 1. Where the speed setting travels (Q1)

**Not on any channel we tap, and not to the printer until the next job starts.**

* **21005 (Colorbox → driver)** (proven 1.1–1.4): Colorbox sent 464 frames of 309 bytes. Their opcodes are only `08 00`
  (status poll, 446), `0D 00`, `2C 00` (12), `36 01`, `36 02` (4), and **every byte after the opcode is zero** in every
  frame. A frame with no payload cannot carry a speed. Between the jobs, while the user changed the speed, only
  `08 00`, `2C 00` and `36 02` were sent. The one query whose reply changes (`2C 00`, an f32 at bytes 5..8: −1.0, then
  65 519.58, then 65 519.52) has the **same** value before job 3 (Low) and job 4 (High), so it is not the speed. It is
  most likely an ink or usage counter (inferred).
* **9100 (RIP → driver)** (proven 0.3, 0.4): the four jobs are byte for byte the same, so the speed is not in the job file.
* **USB between jobs** (proven 1.5): only the idle `4008=11` heartbeat and the `4108=00/08` position latch. Nothing is
  sent when the speed changes. The setting shows up only inside the next job.
* So Colorbox hands the speed to the vendor driver another way, most likely a shared settings file or the registry
  that the driver reads at job start (inferred; not visible in this capture). **This does not matter for OpenDTF**: in
  our app the speed is simply a job parameter.
* The driver's 21005 replies to Colorbox are status and progress only: `08 A0/A1` printing, `08 10` idle, `14 04` job
  done (0.2–0.5 s before the job-end `4008=51`, proven 6.1), `14 19/1A/1B` progress text ("0.01/0.02Meter",
  "00:00:08/00:00:24", "… Square Meter / Hour, … Meter / Hour"), `14 28` operation state as in CAPTURE010. One `08 A3`
  frame came at 11:41:34.892 during job 3 (pass 41). Nothing on USB differs around it. *Capture 012 answers this:*
  `08 A3` appears in every job there, and the low bits of `08 Ax` alternate during printing; it is not a maintenance
  (CAPTURE012 §2.2).

## 2. What differs on USB between High, Medium and Low (Q2)

### 2.1 The print-move divider (proven 3.1, 3.2)

| Speed | Print move tab (0x4050) | Print move divider (0x405C) | ÷ High |
|---|---|---|---|
| High (jobs 1 and 4) | 1600 | **16 058 228** | 1 |
| Medium (job 2) | 1600 | **23 738 412** | 1.4783 |
| Low (job 3) | 1600 | **34 123 869** | 2.1250 |

All 50 print moves of each job use that divider. High is the value OpenDTF already uses (`PROFILE_PRINT`). The larger
the divider, the slower the carriage (CAPTURE009 §2.2, and §3.1 below).

**Unchanged at every speed** (proven 3.6): seek home (tab 400 / 85 667 973), the positioning move before pass 0
(1600 / 38 519 772), the unidirectional return (1600 / **13 649 366**, which is *faster* than any print move), and the
park (850 / 28 075 867, then 50 / 1 817 292 157). Only the moves that fire use the slower profile.

### 2.2 Everything else in the register stream is the same (proven 3.3–3.8)

* With the move lengths and the print divider abstracted, the four jobs write **the same registers with the same values
  in the same order**: the job start (`4008=51`, 4A0F/4078, the head constants 412C/4128/4120–27/4150–5B/4160, the
  `410B=de` 5 s pause, the bit-6 pulses, both seeks, the fire enables), every arm, every feed, the job end. The only
  other difference is the job-start read-modify-write of `0x410B`. It writes back the value it read: 0x1E after the
  driver start-up (job 1), 0x10 after a unidirectional job (jobs 2–4). That is left-over state, not the speed.
* Per pass, `0x4130` (fire start), `0x4134` (W), `R 0x4138` (= W − 1), `R 0x4144`, the feed and YTAB/YDIV are
  identical in all four jobs (200 passes). The fire start is **not** moved for the slower speeds.
* The move lengths follow PASS_SPEC §4 at every speed: print `T = 0x4130 + W + 850` (50/50 per job), return to
  `next 0x4130 − 850` (49/49), positioning (1/1), from an in-flight POS read. The signed step sum from the seek to the
  park is 0–7 in every job (proven 3.7). The 850-count overrun is the same at every speed.
* The upload schedule (4 buffers before the first arm, then 4 ahead) is unchanged (proven 3.8).
* Job 1 vs job 4 (both High): only the move lengths differ (in-flight reads, as in every capture). That is the noise
  floor.

### 2.3 The raster: four head rows move by 1–2 columns (proven 4.1–4.4)

* The EP 0x01 data is 103 775 040 bytes in every job. **Job 1 = job 4 (High)** and **job 2 = job 3 (Medium = Low)**
  byte for byte. High ≠ Medium.
* Every dot is the same (same nozzle, same pass, same drop plane; 5 307 054 dots in every job). In the Medium/Low
  buffers, four head rows sit at a different column:

| Head row | K | C | M | Wa | Y | Wb |
|---|---|---|---|---|---|---|
| Offset at High (= `ROW_OFFSET` / raster model) | 0 | 64 | 249 | 498 | 313 | 562 |
| Medium and Low | 0 | **65** | 249 | **499** | **315** | **564** |
| Shift | 0 | +1 | 0 | +1 | +2 | +2 |

  With these tables every dot of job 1 (High) and of job 2 (Medium) lands on an inked pixel of the layer-A job. Using
  the High table on job 2 misses 298 299 dots (proven 4.4). The weave, the pass count, the masks, the drop sizes and
  the buffer widths do not change.
* Larger offset = the row fires later on an away pass (higher encoder count), i.e. 1–2 columns (35–70 µm) further from
  home. That fits a slower carriage throwing the drops less far ahead. But K and M do not move, the shift is the same
  for Medium and Low, and the fire start does not move, so this is **not a flight-time formula**. It is a per-speed
  table of row alignments, probably from the printer's (or Colorbox's) head-alignment calibration for "high speed"
  vs "low speed" (inferred). Whether a user re-calibration changes these numbers is **unknown**.

## 3. Timing (Q3)

| | High (job 1 / job 4) | Medium | Low |
|---|---|---|---|
| Job (4008=51 … 4008=51) | 47.600 / 46.263 s | 54.128 s | 64.532 s |
| Job start → first arm (start sequence, 5 s pause, seeks) | 8.002 / 8.178 s | 8.045 s | 8.002 s |
| Printing (first arm → last pass done), 50 passes | 37.03 / 35.51 s | 43.26 s (+19 %) | 53.83 s (+48 %) |
| Arm-to-arm period, mean (max) | 0.748 (0.806) / 0.718 (0.793) s | 0.873 (0.935) s | 1.085 (1.151) s |
| Print move: trigger → 410E=05 | 0.297–0.339 s | 0.419–0.468 s | 0.581–0.645 s |
| 410E=05 → next arm (run-out, return, feed) | 0.395 / 0.372 s | 0.403 s | 0.447 s |
| Return move → next arm | 0.310 / 0.307 s | 0.306 s | 0.306 s |
| Firing rate (columns = counts per s) | ≈ 17 900 / 17 600 | ≈ 12 700 | ≈ 9 100 |
| ≈ carriage speed while firing (720 counts/in) | ≈ 630 mm/s | ≈ 450 mm/s | ≈ 320 mm/s |
| Driver status "printing" → idle (NOTES.txt, 21005) | 49.0 / 45.9 s | 54.3 s | 65.2 s |

Proven: rows 1–5 and 7 (checks 5.1–5.6), the firing rates within the ranges of check 5.7. The firing rate is the pass
width W divided by the time from the first firing 410E poll to the 05 poll (16 ms poll interval, so ±5 %). The speed
in mm/s assumes 720 counts per inch (inferred). The rate ratios (High/Medium 1.39–1.41, High/Low 1.93–1.96) are close
to but below the divider ratios (1.478, 2.125). The divider is roughly inverse to the cruise speed, and the
acceleration ramp blurs it (inferred).

* The pass count (50), the feeds and the per-pass overhead do not change. The extra time is **only the slower print
  move and its slower run-out**: +0.14 s per pass at Medium, +0.35 s at Low (print move +0.125 / +0.295 s, run-out
  +0.01 / +0.06 s), for passes of 2 650–3 000 columns.
* No new waits: the start sequence, the 5 s pause and the job end are the same length, and the longest arm-to-arm gap
  in each job is within 0.08 s of its mean (proven 5.2, 5.5).

## 4. Anything else (Q4)

* **No change in white/color order, passes, feather, drying or pauses.** The register stream is the same write for
  write (proven 3.3), and the raster differs only by the row shift (proven 4.3).
* **Direction was Unidirectional in all four jobs**, not Bidirection as the run sheet says (proven 2.1, 2.2). So the
  bidirectional case at Medium/Low **was not captured**: the home-ward fire start (`X1 + 3550`, the 12-count
  flight-time offset of PASS_SPEC §3.1) and the row offsets for home-ward passes at the slower speeds are unknown.
  *Answered by capture 012* (`../capture012/CAPTURE012.md` §1): home-ward `0x4130` = X1 + 3550 / 3539 / 3546
  (High / Medium / Low), and the home-ward buffers use the same per-speed row table, mirrored.
* The job-end flash bookkeeping (`40D0..40D6`) ran partly before and partly after the job-end `4008=51`, with
  different timing in each job. It is vendor bookkeeping, never replicated, and does not depend on the speed.

## 5. Recipe for OpenDTF (Q5)

Start from the existing High path (`one_pass.rs`, `pass.rs`) and change only these, as functional values:

| # | Change | Values | Confidence |
|---|---|---|---|
| 1 | A `PrintSpeed { High, Medium, Low }` job setting (default High), next to `PrintDirection` | | – |
| 2 | Print-move profile per speed (only the move that fires) | tab 1600 always; divider High 16 058 228, Medium 23 738 412, Low 34 123 869 | **proven** (exact, 50/50 passes each) |
| 3 | Row offsets per speed, used by `Pass::column_of` and the weave decode (`weave.rs`) | High [0, 64, 249, 498, 313, 562]; Medium = Low [0, 65, 249, 499, 315, 564] (K C M Wa Y Wb) | **proven** for away passes on this printer; that they are calibration values that may differ per machine is inferred |
| 4 | Keep everything else | 0x4130 = X0 + origin, 0x4134 = W, overrun 850, feeds, YTAB/YDIV, return 1600/13 649 366, positioning 1600/38 519 772, park, start/end sequences, head constants, 4-ahead upload | **proven** unchanged |
| 5 | ~~Medium/Low only with Unidirectional~~ **Superseded by capture 012**: bidirectional works at every speed with home-ward `0x4130` = X1 + 3550 / 3539 / 3546 and the same row table mirrored (CAPTURE012 §4.1) | | proven (012) |
| 6 | Time estimate | per pass ≈ High + 0.14 s (Medium) / + 0.35 s (Low) for ~2 700-column passes; whole job ≈ +19 % / +48 % printing time | measured (one job) |

Code touch points (from reading the current tree; nothing was changed): `opendtf-protocol/src/pass.rs`
(`PROFILE_PRINT` → `PrintSpeed::print_profile()`, `ROW_OFFSET` → `PrintSpeed::row_offset()`, carried in `Pass` like
`origin`), `weave.rs` (the decode that uses `ROW_OFFSET`), `opendtf-usb/src/one_pass.rs` (the print `fast_move` that
uses `PROFILE_PRINT`), and the simulator check `maint/sim.rs` (which accepts only `PROFILE_PRINT.divider` for a firing
move: let it accept the job's speed divider).

**Safety** (memory rule: compute every move from the live position with hard limits; never replay):

* Medium and Low are **slower** than High (larger divider), so the carriage never goes faster than it does today.
  Use exactly the three captured dividers. Never interpolate, never use a divider below 16 058 228 for a print move,
  and never put the slow dividers on the return, positioning or park moves (the vendor does not).
* Move targets do not change with speed (same overrun, same window), so the travel limits, `fast_move`'s range check and
  the commanded-step bookkeeping apply as they are.
* Timeouts are long enough: the slowest print move took 0.645 s to 410E=05 (our limit is 4 s), and `wait_profile_done`
  allows 8 s. The firing check (`R 0x4138 == W − 1`, first fire not ahead of the window) applies unchanged.
* Buffer bounds with the larger offsets: Wb = 564 > SPAN (562). Away: the highest column is `x1 − E − x0 + 564 =
  W − 14` (E = 15), so it fits. Home-ward (not used at Medium/Low per item 5): `x1 − x + 562 − 564 ≥ E − 2`, no
  underflow. Add a debug assertion in `set_dot` that `col < W`.
* Test on the printer in this order: one small Medium job (watch the first pass, 410E and the fire check), then Low,
  then a two-color alignment check (K vs C, M vs Y, Wa vs Wb at High and at Medium). Ask before running anything while
  the official app is open.

## 6. Proven vs inferred vs open

| Claim | Status |
|---|---|
| Speed not in 21005 C2S (payload-free frames), not in 9100 (identical jobs), nothing on USB between jobs | proven |
| How Colorbox passes the speed to the driver (settings file / registry) | inferred, not visible |
| Print divider 16 058 228 / 23 738 412 / 34 123 869, tab 1600 | proven |
| All other writes, profiles, feeds, windows, move formulas, upload schedule unchanged | proven |
| Raster: High = job 1 = job 4; Medium = Low; rows C, Wa +1 and Y, Wb +2 columns at Medium/Low; all dots on ink with the new table | proven |
| Row offsets are head-alignment calibration values (may differ per printer / after re-calibration) | inferred |
| Timing table (job, printing, pass period, print-move time) | proven; mm/s inferred (720 counts/in) |
| Divider roughly inverse to cruise speed | inferred (rate ratios 1.40 / 1.95 vs 1.478 / 2.125) |
| All four jobs unidirectional (run sheet said Bidirection) | proven |
| Bidirectional Medium/Low: home-ward fire start and offsets | proven in capture 012 (X1 + 3539 / 3546; same row tables) |
| `08 A3` status once during job 3 | not a maintenance (capture 012: in every job) |
| the `2C 00` reply value | open (decreases slowly over the day; ink/usage counter, inferred) |

**Next capture (proposed):** done as capture 012 (Bidirection × High / Medium / Low, `../capture012/CAPTURE012.md`).
Still open after 012: the vendor driver's trigger for its mid-job head clean (a long continuous bidirectional print
with the driver's auto-clean settings noted), and whether the per-speed offsets change after a user alignment.

## Scripts (run with `OPENDTF_CAPTURES=<captures dir> PYTHONDONTWRITEBYTECODE=1 python3 -I …`)

| File | Purpose |
|---|---|
| `cap011.py` | Streams the pcap (mmap) into an op list (W/Q/R/D/V for device 20), cached in `$OPENDTF_CACHE` or `$TMPDIR`; 21005 tap frames. `configure('012')` points it at another capture with the same layout |
| `passtab11.py` | Job windows and per-pass table (arm, fire window, print move, time to 410E=05, feed, 4138/4144); `python3 -I passtab11.py [job]` |
| `raster11.py` | Pass buffers → dots (via `../double_white/decode.py`), the per-row shift, the on-ink check with a row-offset table |
| `verify011.py` | Re-checks every proven claim (32 checks) → ALL PASS |
