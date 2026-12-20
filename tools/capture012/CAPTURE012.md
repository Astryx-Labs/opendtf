# Capture 012: print speed High / Medium / Low, bidirectional (analysis only)

Source: `$OPENDTF_CAPTURES/012/usb-012-20261220-121059.pcap` (USBPcap, full payload, printer = USB device **20**),
`tap-21005/conn-1-20261220-121145.log` + `conn-1.c2s.bin`, `tap-9100/conn-1..4`, `NOTES.txt`, `RUNSHEET.md`. Nothing
here came from a vendor binary, and nothing here talked to USB. Every claim marked *proven* is checked by
`verify012.py` (`OPENDTF_CAPTURES=… PYTHONDONTWRITEBYTECODE=1 python3 -I verify012.py` → **ALL PASS**, 34 checks, about
15 s with the op cache; the first parse of the 442 MB pcap adds ~5–20 s depending on the share). Checks marked [011]
compare with capture 011 and are skipped when it is absent. Times are the PC clock (UTC−6). Notation as in
`../pass_analysis/PASS_SPEC.md` and `../capture011/CAPTURE011.md`; K = 1.8829 steps per count, 1 count = 1 column.

| Fact | Value |
|---|---|
| Jobs on USB | 1 High 12:12:35.295–12:13:05.762, 2 Medium 12:14:19.545–12:14:56.714, 3 Low 12:15:18.119–12:16:45.520 (with a 38.9 s clean), 4 High 12:17:06.001–12:17:36.065 (proven 0.2) |
| 9100 jobs | all four byte-identical, and identical to 011's (and 009's) job. Neither speed nor direction is in the job file (proven 0.3, 0.4) |
| Direction | **all four jobs bidirectional, Low included**: n even away, n odd home-ward, 25 + 25, no return moves (proven 1.1, 1.2) |
| Print divider | the same per speed as unidirectional, both directions: 16 058 228 / 23 738 412 / 34 123 869, tab 1600 (proven 1.3) |
| Away fire start | `X0 + 2976` at every speed (unchanged, proven 1.4) |
| **Home-ward fire start** | `X1 + 3550` High (= PASS_SPEC, = OpenDTF), **`X1 + 3539` Medium**, **`X1 + 3546` Low** (25/25 each, proven 1.5) |
| Row table | one table per speed, used mirrored for home-ward passes: High [0, 64, 249, 498, 313, 562], Medium = Low [0, 65, 249, 499, 315, 564] (K C M Wa Y Wb), every dot on ink (proven 2.3, 2.4) |
| Printing time (50 passes) | High 20.08 / 19.55 s, Medium 26.92 s, Low 38.60 s: −46 %, −38 %, −28 % vs unidirectional (proven 3.3, 3.6) |
| Job 3 pause | a full **head clean** (the vendor's normal clean, MAINT_SPEC §2) inserted after pass 35, 38.86 s, then printing resumed at pass 36 with no film movement (proven 4.1–4.5) |
| What triggered it | the **vendor driver**: a counter of printed passes, kept across jobs and sessions, reaching its **PassInterval of 800** (§2.4; from the driver's settings file and its own log, not from USB) |

---------------------------------------------------------------------------------------------------

## 1. Bidirectional at each speed (A)

### 1.1 Registers and motion (proven 1.1–1.7)

| | High (jobs 1, 4) | Medium (job 2) | Low (job 3) |
|---|---|---|---|
| Print move tab / divider, both directions | 1600 / 16 058 228 | 1600 / 23 738 412 | 1600 / 34 123 869 |
| Away `0x4130` | X0 + 2976 | X0 + 2976 | X0 + 2976 |
| Home-ward `0x4130` | **X1 + 3550** | **X1 + 3539** | **X1 + 3546** |
| `0x4134`, `R 0x4138`, feeds, YTAB/YDIV | as 011 (W = X1 − X0 + 563, 4138 = W − 1) | same | same |
| Moves | positioning (1600 / 38 519 772) before pass 0 only; no return moves; park 850 / 28 075 867 then 50 / 1 817 292 157 | same | same (+ the clean, §2) |

* With X1 taken from the away pass of the same width (X1 = X0 + W − 563), the home-ward fire start is X1 + 3550 /
  3539 / 3546 in 25/25 passes of each job. The pass windows themselves (X0, X1, W) are the same as unidirectional.
* Every print move follows PASS_SPEC §4.1 for bidirectional printing, from an in-flight `POS` read:
  away `T = max(far + 850, next 0x4130 + 850)`, home-ward `T = min(far − 850, next 0x4130 − 850)`, `STEPS =
  floor(K·|T − p|)` (50/50 per job). The signed step sum from the seek to the park is within ±2. Same 850-count
  overrun at every speed.
* The print-move time is the same in both directions at each speed (proven 3.5).

### 1.2 Raster: one row table per speed, mirrored for home-ward passes (proven 2.1–2.5)

* Job 1 = job 4 (High) and job 2 = job 3 (Medium = Low) byte for byte, both directions. The **away** buffers are
  byte-identical to capture 011's unidirectional buffers of the same speed (25/25).
* Home-ward buffers use the same per-speed table H, mirrored: `col = X1 − x + 562 − H[r]` (as `Pass::column_of`).
  With H High and F = 3550 every dot of job 1 lands on ink; with H Medium/Low and F = 3539 every dot of job 2 lands
  on ink. Moving the Medium home-ward constants by ±1 count puts 253 272 dots off ink, and the High home-ward
  placement on job 2 misses 306 436, so the fit is exact.
* In encoder terms (where row r fires image column x): away `P = x + H[r] + 2976`; home-ward `P = x + H[r] + F − 562`.
  The home-minus-away difference is **+12 counts at High** (PASS_SPEC's flight-time offset), **+1 at Medium**,
  **+8 at Low**.
* Medium and Low share the buffers but differ by 7 counts in the home-ward fire start. The offset is not monotonic
  in speed (12 / 1 / 8 for ≈ 630 / 450 / 320 mm/s), so these are **per-speed calibration values** (a bidirectional
  alignment per speed, set in the vendor driver or the printer), not a flight-time formula (inferred). The row
  shifts of CAPTURE011 §2.3 are likely the same kind of values.

### 1.3 Does OpenDTF's High bidirectional match jobs 1 and 4? **Yes** (proven for the formulas)

`crates/opendtf-protocol/src/pass.rs`: `fire_start` Toward = `x1 + origin + 574` = X1 + 3550; `column_of` Toward =
`x1 − x + SPAN − ROW_OFFSET[r]`; `ROW_OFFSET` = the High table; `PROFILE_PRINT` = 1600 / 16 058 228; `OVERRUN` 850.
These are exactly the values that put every dot of jobs 1 and 4 on ink (check 2.3) and give the vendor's fire starts
(check 1.5). The move formula is PASS_SPEC §4.1, which `one_pass.rs` implements from the live position.

### 1.4 Low really prints bidirectionally

Job 3 has 25 home-ward passes, no return moves, and the Low divider in both directions (proven 1.1–1.3). The ~65 s
in the notes came from the 21005 status times (87.5 s) minus a pause estimate of 22 s. On USB the clean took
**38.86 s** (the last feed of pass 35 at 12:15:53.464 to the arm of pass 36 at 12:16:32.319). Printing without it
is 38.60 s, 28 % less than unidirectional Low (53.83 s). Colorbox and the driver do not force unidirectional at Low.

## 2. The mid-print maintenance in job 3 (B)

### 2.1 USB sequence (proven 4.1–4.5; `python3 -I bidi12.py pause`)

Pass 35 (home-ward) completes normally, including its feed. Right after `R 0x4144`, instead of the per-pass constants
and the next arm:

| Time | Step | Values |
|---|---|---|
| 12:15:53.78 | bracket `R 4A0C, 4A0E, 40C0`; **park** home-ward | 4003 = floor(K(2268 − 142)) steps, **tab 400 / div 45 503 527** (a park profile used only here and before a film cut) |
| 12:15:54.80 | final approach | 267 = floor(K·142), 50 / 1 817 292 157 → count ≈ 2 |
| 12:15:55.72 | **cap**: tray up 3350 (`40C0=3A`, c0/c4/c1/c0) | |
| 12:15:57.06 | **pump 0.334 s**, capped | MAINT_SPEC phase 1 |
| | soak, 4.1 s | phase 2 (the idle motor is already stopped during a job, so no 4A0F/4078 writes) |
| 12:16:01.65 | tray down to the sensor | phase 3 |
| 12:16:03.30 | X away 2935 steps (400 / 85 667 973) → count 1571 | wipe start |
| 12:16:04.63 | tray up 1550 (wipe height) | |
| 12:16:05.52 | X away 3470 steps → 3413 | **wipe** sweep |
| 12:16:07.08 | tray down to the sensor (panel "Move Tray", 14 28 = 10.0) | |
| 12:16:08.14 | X home-ward 6426 = floor(K·3413) → −10 | |
| 12:16:10.81 | X away 18 = floor(K·10), 50 / 1 817 292 157 → +1 | trim to 0 (new, not in the standalone clean) |
| 12:16:11.30 | **pump 4.010 s**, tray at the sensor | phase 4 (drain) |
| 12:16:15.66 | tray up 2000 | phase 5 |
| 12:16:16.56 | **pump on 8.100 s** + head block: `412C=0x0019FFCE`, 4120–27, 4150–5B, 4160, `4128=0x7F28`, 4130=0, 4134=1, `410B=10,10,DE` … 8.085 s … `5E,5E`, 4108=0C, 1E | phase 5 (status 08 A0 01 on 21005) |
| 12:16:24.81 | tray down (len 1999) | phase 6 |
| 12:16:25.70 | **pump 6.111 s**, tray at the sensor | phase 6 (drain) |
| 12:16:32.19 | tray down to the sensor again (already there) | instead of phase 7's cap |
| 12:16:32.31 | `410B` bit-6 pulse (1E/5E/4108=0C/1E), per-pass constants 4120–27/4150–5B, upload one buffer (2 097 152 + 70 048 B), arm **pass 36** (away) | |
| 12:16:32.33 | print move 13 003 = floor(K(max(6050 + 850, 6057 + 850) − 1)) from home | no positioning move |

* **It is the vendor's normal head clean** (MAINT_SPEC §2 phases 1, 3, 4, 5, 6; pumps 300 / 4000 / 8000 / 6000 ms
  vs 0.333 / 4.104 / 8.044 / 6.043 s in capture 005), with: a park and cap first (the head was printing), no
  idle-motor stop/restore, no flash bookkeeping, a trim move to 0 after the carriage return, and a tray-down + re-arm
  instead of the final cap. OpenDTF's `Printer::clean` (`crates/opendtf-usb/src/maint.rs`, `clean_inner`) is the same
  operation. It is not a spit/flush: no EP 0x01 data, the fire is not armed, and pump time totals 18.6 s.
  Colorbox's "Power ink flushing" (capture 013, `../capture013/CAPTURE013.md`) is this same clean with a 5 s capped
  pump and an 8.3 s soak in front.
* It started after a **completed** pass (pass 35, home-ward, ending near count 2268), after its feed. The film was not
  moved (no `40A4` write), the fire enables (`400A`, `40E0`) were not touched, and pass 36 continued with the same
  index, window, feed and weave as in the other jobs (proven 1.6). Registration is kept by doing nothing to Y.
* The resume did **not** restore `412C`/`4128` to the job values (0x007DFFCE / 0xBEBC); passes 36–49 ran with the clean
  values (proven 4.5). Those registers matter only in the `410B=DE` head block (inferred), so this did not change the
  print.

### 2.2 What the 21005 status shows (proven 4.7–4.10)

* Colorbox sent only `08 00` polls during the clean, and every C2S frame of the capture is payload-free. The driver
  decided the clean itself.
* The operation state `14 28` stayed **14.0 = printing** (one 10.0 "Move Tray" at the tray-down after the wipe). The
  panel kept "Print 68.70 %". There is no cleaning state for this event.
* `08 xx 01` (byte 2 bit 0) is set exactly while a `410B=DE` head block runs (the 5 s job-start block and the 8 s
  block here: 28 frames, all inside the 5 blocks). It is not a maintenance flag. `08 A0`/`08 A1` alternate with the
  1 s poll. `08 A3` appears in every job (12:12:53, 12:14:45, 12:15:47, 12:17:21), so capture 011's single `08 A3`
  was not a maintenance either (and 011 had no maintenance on USB, proven 4.11 [011]).

### 2.3 Capture 011 job 3

No maintenance: only the four job-start pumps, no 45 503 527 park, and the longest arm-to-arm gap is 1.151 s
(proven 4.11 [011]).

### 2.4 The trigger: a pass counter (800 passes, across jobs)

**Answer** (found after this decode, 2026-12-20). The source is a read-only search of the vendor driver's *text*
settings and its own text log on the capture PC. No binary was opened. Only the functional values are used here.
* The driver's auto-clean settings for "clean while printing" are: enabled, the normal head clean, **PassInterval
  = 800**. A saved pass counter goes with them.
* The counter goes up by one per printed pass. It runs **across jobs and Colorbox sessions**: it is saved when the
  driver exits. It goes back to 0 after each auto-clean.
* The driver's log for this session shows it: the counter was 664 at the start of job 1, 714 at job 2 and 764 at
  job 3 (+50 per job, whatever the speed). It reached **800 after pass 36 of job 3**, which is exactly the pause
  above. It was 14 at the start of job 4 (36 + 14 = 50).
* The same log line ("passInterval = 800") appears at the clean in capture 008 (12-18 19:19). The 004 event fits
  the same rule with a counter carried over from earlier sessions.
* Other auto-clean settings next to it, noted for later. These are not implemented:
  * a clean once a day while the printer is idle and ready (an interval of 86 400 s);
  * a 5 s spit before every job, disabled on this printer (its spit switch is off).

The evidence below was written before the answer was known. It explains why no USB-side rule fitted: the counter
lives on the PC and carries over between sessions.

* No visible cause on USB: every register read during pass 35 returned a value already seen in passes 0–34 (proven
  4.6), and no Colorbox command came in. So the vendor driver uses its own rule (inferred).
* The same event happened in earlier captures (`python3 -I history12.py`, measured, not in verify):

| Capture | When | After |
|---|---|---|
| 004 | 12-18 12:34:00 | pass 68 (index 67, home-ward) of the first job of the session, ≈ 100 s after start-up |
| 008 | 12-18 19:19:12 | pass 112 (index 111, home-ward) of job B (double white), the second job of the session |
| 012 | 12-20 12:15:53 | pass 36 (index 35, home-ward) of job 3, ≈ 255 s after start-up |

  No such event in 005, 007, 009 (450 passes, 300 of them bidirectional, ≈ 8 min), 011 (200 passes, 6.7 min) or the
  later jobs of 004 (300 passes in 12 min after the user's cleans). So it is **not** a fixed pass count, printing
  time or wall-clock time since the session start or since the last clean seen on USB. All three came right after a
  **home-ward** pass (carriage near home), 3/3. The on-board flash slot the driver rewrites after each job holds only
  a date/time stamp (day, month, year, hour, minute), not a clean counter (measured, bytes 0–11 of slot 0x10).
  Most likely a driver setting (an "auto clean during printing" interval) with state kept on the PC (inferred).

## 3. Timing (C) (proven 3.1–3.6)

| | High (job 1 / job 4) | Medium | Low |
|---|---|---|---|
| Job (4008=51 … 4008=51) | 30.467 / 30.064 s | 37.169 s | 87.401 s (48.55 s without the clean) |
| Job start → first arm | 8.04 / 8.02 s | 8.01 s | 7.90 s |
| Printing (first arm → last pass done), 50 passes | 20.08 / 19.55 s | 26.92 s | 38.60 s + 38.86 s clean |
| vs unidirectional (011) | −46 % / −45 % | −38 % | −28 % |
| Arm-to-arm mean (max) | 0.403 (0.448) / 0.392 (0.431) s | 0.540 (0.582) s | 0.777 (1.086 = pass 36 from home) s |
| Print move trigger → 410E=05, both directions | 0.30–0.34 s | 0.42–0.48 s | 0.58–0.65 s (0.92 s pass 36) |
| Clean (last feed → next arm) | – | – | 38.86 s, pump 18.6 s |

## 4. Recommendations (D)

### 4.1 Medium / Low with bidirectional: the minimal recipe

Add to the CAPTURE011 recipe (`PrintSpeed { High, Medium, Low }`):

| # | Change | Values | Confidence |
|---|---|---|---|
| 1 | Print divider per speed, both directions | 16 058 228 / 23 738 412 / 34 123 869, tab 1600 | proven |
| 2 | Row table per speed, the same table mirrored in `column_of` Toward | High [0,64,249,498,313,562]; Medium = Low [0,65,249,499,315,564] | proven (all dots on ink) |
| 3 | Home-ward fire start per speed: `fire_start` Toward = `x1 + origin + B` | B = **574** High (today), **563** Medium, **570** Low (= F − 2976 with F 3550 / 3539 / 3546) | proven for this printer; calibration values (inferred) |
| 4 | Keep: away fire start, W, overrun 850, the bidirectional move formula, positioning before pass 0 only, feeds, park, start/end | unchanged | proven |
| 5 | Remove the "Medium/Low only unidirectional" restriction of CAPTURE011 item 5 | | |
| 6 | Time estimate (bidirectional, ~2 700–3 000-column passes) | per pass ≈ 0.40 / 0.54 / 0.78 s | measured |

Medium's home-minus-away offset (1 count) is far from High's 12 and Low's 8, which looks like a calibration that
was tuned per speed (or not tuned at all). Use the vendor values first, then print a bidirectional alignment test at
Medium and Low (vertical lines printed in both directions) and offer the offset per speed as a user calibration,
clamped to ±20 counts of these values.

Safety: nothing new. The print moves are slower than High, the targets use the same 850 overrun, so the travel
limits and the firing check (`R 0x4138 == W − 1`) apply unchanged. The home-ward window is 11 / 4 counts closer to
home than at High, so all limits stay inside what High already uses.

### 4.2 A safe scheduled clean between passes or items

Do exactly what the vendor did, built from OpenDTF's existing pieces (`maint.rs`), never inside a pass:

1. **Where**: only after a pass has completed (`410E=05`, `R 4138 == W − 1`) and its feed has been written, and only
   after a home-ward pass (carriage near home; the vendor did this 3/3) or between gang-sheet items. Never while a
   move is in flight; wait for `400F` bit 0.
2. **Park**: from the live position, home-ward to 142 then the slow approach to 0 (`fast_move` with the existing park
   profile 850 / 28 075 867, or the vendor's 400 / 45 503 527, which is slower), then check the encoder is within
   ±15 of home.
3. **Cap**: `tray_up(3350)` (carriage at home, tray at the sensor).
4. **Clean**: the body of `clean_inner` without `idle_motor_stop/restore` and without the final cap: `pump(300)`
   capped, soak 4 s, uncap, wipe (2935 / tray 1550 / 3470), tray down, `return_home`, a trim to 0 from the live
   position if |count| > 5 (slow profile), `pump(4000)`, `tray_up(2000)` + `pump_mic(8000)`, tray down, `pump(6000)`.
   Pump total 18.3–18.6 s, within `PUMP_MAX_TOTAL_MS` (20 s); `run()`'s pump-off on every exit path applies.
5. **Resume**: `tray_down()` (confirm `4A0C` bit 1 = 0), the `410B` bit-6 pulse, the per-pass constants, and restore
   `412C`/`4128` to the job values (the vendor leaves the clean values; restoring the values used for every other
   pass is the conservative choice). Then arm the **same next pass index** with no feed, and compute its print move
   from the live position at home (`T` per PASS_SPEC §4.1; the vendor moved 13 003 steps in one move including the
   pre-roll; using our positioning move to `T_pre` first is equally fine). Do not touch Y: registration is kept
   because the film never moves.
6. **Upload**: keep the 4-ahead buffers on the board; the vendor uploaded one more buffer just before the arm.
7. **Never**: write flash (`0x40D0–0x40DF`, `0x5000–0x5FFF`), replay any captured length, or exceed the observed pump
   runs (0.33 / 4 / 8 / 6 s) or tray heights (1550 / 2000 / 3350).

**Trigger** (§2.4): a counter of printed passes kept across jobs and sessions; clean when it reaches the interval
(the vendor's is 800), reset after any completed clean. OpenDTF: Preferences → Printer → "Clean every" Off / 400 /
800 / 1600 passes (off by default until live-tested), the counter saved with the preferences, plus "Clean at the
next safe point" on request. OpenDTF also prefers a gang-sheet gap within 20 passes over the next home-side pass.

## 5. Proven vs inferred vs open

| Claim | Status |
|---|---|
| All four jobs bidirectional, Low included; no return moves | proven |
| Dividers per speed in both directions; away fire start unchanged | proven |
| Home-ward fire start X1 + 3550 / 3539 / 3546 | proven |
| One row table per speed, mirrored home-ward; every dot on ink; fit exact | proven |
| OpenDTF's High bidirectional formulas match jobs 1 and 4 | proven (formulas) |
| The bidirectional offsets and row shifts are calibration values | inferred |
| Job-3 pause = the normal head clean after a completed pass, film not moved, same pass index after | proven |
| `412C`/`4128` left at clean values after the resume | proven; harmless (inferred) |
| Colorbox did not request it; no printer register asked for it | proven (for the registers read) |
| The trigger rule | a pass counter across jobs, PassInterval 800, reset after each clean (§2.4, from the driver's text settings and log) |
| `08 xx 01` = head block running; `08 A3` not maintenance | proven |
| 0D 01 reply f32 1.0 in 011 (uni) vs 2.0 here (bidi): perhaps the direction setting | open |

## Scripts (run with `OPENDTF_CAPTURES=<captures dir> PYTHONDONTWRITEBYTECODE=1 python3 -I …`)

| File | Purpose |
|---|---|
| `cap012.py` | Points `../capture011/cap011.py` at capture 012 (`configure('012')`; device 20). Same op cache scheme |
| `bidi12.py` | Bidirectional move formulas, home-ward X1, timing, and the job-3 clean as an event list (`bidi12.py pause`) |
| `raster12.py` | Direction-aware on-ink check and the home-ward row-constant fit (`python3 -I raster12.py`) |
| `history12.py` | Scans all captures for job starts, passes, pumps and the 45 503 527 park (mid-job cleans) |
| `verify012.py` | Re-checks every proven claim (34 checks) → ALL PASS |

`../capture011/passtab11.py` and `raster11.py` are reused unchanged.
