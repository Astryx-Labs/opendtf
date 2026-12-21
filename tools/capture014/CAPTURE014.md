# Capture 014: hold-to-move (analysis only)

Source: `$OPENDTF_CAPTURES/014/usb-014-20261220-180104.pcap` (USBPcap, full payload, printer = USB address **29**,
VID 04B4 PID 00F1), `tap-21005/conn-1-20261220-180302.log` (Colorbox ↔ vendor driver), `NOTES.txt`, `RUNSHEET.md`.
Nothing here came from a vendor binary, and nothing here talked to USB. Every claim marked *proven* is checked by
`verify014.py` (`OPENDTF_CAPTURES=… PYTHONDONTWRITEBYTECODE=1 python3 verify014.py` → **46 checks, ALL PASS**, < 1 s).
Times are the PC clock (UTC−6). Notation: `W a=v` write, `R a` read. K = 1.8829 X steps per count. "count" = the latched
`0x417C` encoder value. 720 counts/in (28.35 counts/mm) and 286.65 film steps/mm are taken from PASS_SPEC.

| Script | Purpose |
|---|---|
| `cap014.py` | `../capture011/cap011.py` with `configure('014', 29)`, plus 1428 states, u32 reads and a folded dump (`python3 cap014.py 18:04:18 18:04:21`) |
| `holds.py` | Event table: key runs, X/tray starts with their profiles, stop patterns, film starts and stops, and cruise speeds |
| `verify014.py` | Re-checks every proven claim (46 checks) |

## 0. What was actually pressed

**The user used the printer's front-panel arrow keys, not Colorbox buttons** (proven 0.2, 1.1). After 18:04 Colorbox
sends only `0800` status polls and `2C00` acks on 21005. The key register `0x400D` shows the panel codes, and the vendor
driver (the USB host) acts on them exactly as in CAPTURE010 §3. So this capture is CAPTURE010's mechanism, this time
with long holds.

| # | Run-sheet step (mapped from the USB data) | 400D | Held (first..last key poll) | What the driver did | Result |
|---|---|---|---|---|---|
| A | 1 tap Right | 79 | 15.644–15.721 (0.08 s) | capped, so **uncap only** (tray down to the sensor), then an X stop pattern. No X move | count 0 |
| – | (an extra tap, probably because nothing visible happened) | 79 | 16.522–16.614 | dropped (the driver was busy uncapping) | – |
| B | 2 hold Right | 79 | 18.768–20.084 (1.32 s) | **one** AWAY move to the far end, stopped on release | 0 → **10 196** (+360 mm) |
| C | 3+4 hold Left (one press) | 72 | 21.877–23.878 (2.00 s) | **one** HOME-ward move to count 0. It **ended by itself at home** while the key was still held | 10 196 → −10 |
| – | (automatic) | – | – | idle motor restored, **auto-cap** (1428 10.0, tray up 3350) | capped |
| D | 5 tap Down | 75 | 27.983–28.061 (0.08 s) | open-ended forward feed, stopped on release | +1 781 steps (+6.2 mm) |
| E | 6 hold Down | 75 | 29.080–30.650 (1.57 s) | same | +13 271 (+46.3 mm) |
| F | 7 tap Up + hold Up (only **one** press on the bus) | 76 | 31.885–32.923 (1.04 s) | open-ended **reverse** feed, stopped on release | −8 914 (−31.1 mm) |
| – | 8 Home (toolbar) | – | – | **nothing** on USB or on 21005 (already home and capped) | – |

The mapping is *likely*: there are no per-step times, but the directions, durations and the stop at home fit the run
sheet. The user's holds were shorter than the "~3 s" on the sheet (1.0–2.0 s).

**Key names (likely, a correction to CAPTURE010 §1):** here the first key of the run sheet ("tap Right") is 0x79, and
the key that "stopped by itself at home" ("Left") is 0x72. CAPTURE010 named them the other way round, inferred only from
the order of presses. The *functions* are unchanged and proven (0x79 = away from home, +counts; 0x72 = toward home).
`keys.rs` uses the CAPTURE010 names (`Key::Left` = 0x79). Confirm with the user which printed arrow is which before
renaming anything. If 0x79 is the key printed "Right", then home is at the left end.

## 1. Starting a held move (Q1)

### 1.1 Carriage X (proven 2.1–2.8, 3.x)
Started 43–44 ms after the first key poll (proven 5.12):
```
R 4058..5B                      ; steps the last move made (read at every press)
R 4A0C, R 4A0E, R 40C0 (=38)     ; tray at its sensor? (4A0C bit 1 clear = down). If capped: uncap instead (1.3)
R 400B ; W 400B = R ; R 400B ; W 4AE0 = 00
W 4050..51 = 850 ; W 405C..5F = 28 075 867 ; W 4054..57 = LEN      ; profile + length, one transfer
AWAY: W 400B = 46, 43, 42        LEN = floor(K × (13 890 − count))  ; the vendor's fixed far end, 13 890 counts
HOME: W 400B = 44, 41, 40        LEN = floor(K × count)              ; exactly home (count 0)
```
* **One move to the end of travel, not chunks:** one start strobe per hold. `0x400F` reads 0x10 (running) on all 17
  polls from the start to the stop or the deceleration. There is no idle reading and no re-trigger (proven 3.AWAY, 3.HOME).
* **Profile = the fast park profile** (tab 850 / div 28 075 867, PASS_SPEC §4), the same as CAPTURE010's panel moves.
  This is **not** OpenDTF's jog profile (PROFILE_SLOW, tab 1600 / div 38 519 772). Measured: cruise **7 040 counts/s ≈ 248 mm/s**
  both ways (proven 3.3), acceleration ramp ≈ **0.22 s** (0.218 / 0.216 s, proven 3.4).
* Direction = 400B bit 1 (0x02 away, 0x00 home). The 0x40 base and the 46→43→42 (load → go → idle) shape are the
  same as every X move in PASS_SPEC.
* Pre-steps: the tray check, then `W 4AE0=00`. The idle motor (`4A0F=00`, `4078..7B=00`) is switched off by a
  housekeeping loop about 0.1 s *after* the start, not before it (§6.4).

### 1.2 Film Y (proven 5.1–5.3, 5.12)
Started 37–56 ms after the first key poll:
```
R 40A4 (=00), R 40A1 ; W 40A4=04, 40A1 = 1A (forward, Down) | 18 (reverse, Up),
W 4080..81 = 800, W 4084..87 = 0x7FFFFFFF, W 408C..8F = 45 432 303 ; W 40A4=01 ; W 40A4=00
```
* An open-ended length (0x7FFFFFFF). The profile is **exactly `plan_media_feed`'s** (table 800, divider
  ⌊1 135 807.599 × √1600⌋ = 45 432 303, proven 5.3), the one CAPTURE009's +100 / −60 mm cut feeds use. The only difference is the length.
* Cruise **≈ 8 000 steps/s ≈ 28 mm/s** both ways (proven 5.9). This matches CAPTURE009: 100 mm took 3.8 s (proven 5.10).
  The ramp is ≈ 0.23 s.
* One start per hold. `0x40A0` reads 0x00 (feeding) on every poll until the stop (proven 5.5–5.7).

### 1.3 From capped (proven 2.2, 2.7, 4.8)
The first X press from capped only uncaps: tray down `W 40C0=38`, tab 400 / div 85 667 973 / len 0x7FFFFFFF,
`W 400B=C6,C3,C2`, until the sensor stops it (`400F` 0x10 → 0x12 → **0x13**). The key had already been released (at
15.803, before the tray even started), so the driver then sent the X stop pattern (§2.1) with nothing moving and made no
X move. A second press during the uncap was dropped. The film keys need no uncap.

## 2. Stopping on release (Q2)

### 2.1 Carriage X: a stop request on 0x400B bit 2 (proven 4.1–4.8)
```
first 0x400D == 0x60 poll  --92 ms-->  R 400B ; W 400B=R(42) ; R ; W 400B=R|4 (46) ; R ; W 400B=R ; R ; W 400B=R|4
                                        ... poll 400F: 0x16 (stopping) ... 0x17 (stopped) ...
                                        R 400B (46) ; W 400B = R & ~4 (42)            ; clear bit 2 once bit 0 is set
```
* **The stop is a load-without-go:** bit 2 is set and bit 0 (go) is never set. Bit 2 is **left set until `0x400F` bit 0**
  reports the motor done (0.141 s), then cleared within 1 ms (proven 4.4). It is not a new move to the current position
  and it is not a new length.
* 400F after a stop: **0x16 → 0x17** (bit 2 = stop seen, bit 1 = ended before its length; the tray-down that the sensor
  ended also shows bit 1: 0x12/0x13). After a natural end: **0x18 → 0x19** (bit 3 = decelerating). Proven values; the
  bit meanings are inferred.
* **Timing:** motor done ≤ **0.141 s** after the stop write. The carriage came to rest at 10 196, ≈ **800 counts
  (≈ 28 mm)** past its estimated position at the stop write (proven 4.5). The whole run fits "cruise × (stop − start)"
  to 0.4 % (proven 4.6), so the deceleration covers about the same distance as the acceleration. Its exact shape is not
  resolved (the encoder is sampled only once a second).
* **Overrun seen by the user:** key up (between 20.084 and 20.163) → 80 ms poll → 92 ms to the stop write → ≈ 28 mm
  deceleration. That is **≈ 50–70 mm past the release** at 248 mm/s.
* `0x4058..5B` then reads the **steps actually made** (19 180 = encoder / K within 10 counts, proven 4.7). This is the
  exact way to update a commanded-step counter after a stopped move (PASS_SPEC §4.3).

### 2.2 Film: 40A4 04 → 00 without 01 (proven 5.4–5.7)
```
first 0x60 poll --44 ms--> R 40A4 (=00) ; W 40A4=04 ; R 40A2 (=03) ; R 40A4 (=04) ; W 40A4=00
                 +48–80 ms: the same block again
40A0: 0x00 (feeding) -> 0x06 (stopping) -> 0x07 (idle) 0.221–0.227 s after the first stop write
```
The deceleration is ≈ 0.22 s, about 900 steps (≈ 3 mm). Together with the poll and the 44 ms, the film overruns the
release by ≈ 4–5 mm. In this session the feed motor idles at **0x07**, never 0x09 (proven 5.13). `jog.rs` already
accepts both.

### 2.3 Tap vs hold
There is no difference in the commands. A tap is a hold whose release comes at once: the same start and the same stop.
The tap D fed 1 781 steps (6.2 mm); CAPTURE010's X taps moved ≈ 83 mm each. The distance of a vendor tap is the release
latency plus the ramps, so it is imprecise.

## 3. "Left stopped on its own at home" (Q3), proven 2.6, 3.5, 4.9, 4.10
The HOME-ward move's length was **⌊K × count⌋ = 19 198 = exactly home** (count 10 196 latched at the press). It ran its
full profile: 400F 0x10 → **0x18** at 23.371 (the ramp model predicts the deceleration at 23.368) → **0x19**, with
**no stop write**. The encoder read −10. It is **not a sensor stop**: bit 1 stays clear (a sensor-ended move reads
0x12/0x13), and `40B3` stays 0x03 across the arrival (proven 4.11). The key was still held for another 0.29 s, and the driver ignored it.
1.52 s after 0x19 it restored the idle motor and **capped automatically** (1428 10.0, tray up 3350, tab 400 /
div 85 667 973, `400B=C4,C1,C0`, 40C0=3A).

The far-end side is the dangerous one: an AWAY hold targets **13 890 counts**. That is above OpenDTF's default travel
(13 600), within 10 counts of `TRAVEL_CEILING`, and inside the range where the far-end stop latches the printer
(13 001–13 966). If the release were missed, the vendor would drive to 13 890.

## 4. Film forward and back (Q4), proven 5.1–5.11
* The same mechanism both ways. Only `40A1` differs (1A forward, 18 reverse). The length is 0x7FFFFFFF in both
  directions: **no length cap at all**. The feed runs until the stop.
* The reverse feed is exactly like the forward one: the same profile, speed and stop. Here it pulled back 31.1 mm in
  1.04 s. The driver keeps no budget: it reversed 31 mm after 52.5 mm forward. CAPTURE010 saw −22.5 mm in three taps.
* Film position: `0x4A04..07` (u32 steps) 3 616 → 5 397 → 18 668 → 9 754 (proven 5.8). The driver reads it about
  once a second.

## 5. Continuity (Q5)

| | Vendor (this capture) | OpenDTF today (`jog_hold` / `feed_hold`) |
|---|---|---|
| Starts per hold | **1** (X: one 400B strobe; film: one 40A4=01) | one checked move per 20 mm (X) / 5 mm (film) |
| Gaps while held | **none**: 400F = 0x10 / 40A0 = 0x00 on every poll (17 / 15 / 10 polls) | `wait_settled` 300 ms + `ready_for_manual` + latch per chunk, plus the ramps: ≈ 1–2 s stop-and-go |
| Speed | X 248 mm/s (fast park profile), film 28 mm/s | X PROFILE_SLOW in 20 mm hops, film 5 mm per-pass feeds |
| Ends | release → stop pattern; HOME at count 0; AWAY at 13 890 if never released | release checked between chunks; travel limit; 200 mm film cap |

## 6. Recipe for fluid hold-to-move in OpenDTF (functional values only)

Principle: **one bounded move per hold**. The target is computed from the live position and clamped to the calibrated
travel, so the motion **ends by itself at a safe place even if the stop is never sent**. The stop on release only
shortens it. Never 0x7FFFFFFF, and never the vendor's 13 890.

### 6.1 Carriage
1. Pre-checks as `jog()`: pump off, disarm, 400F bit 0 set and `& 0x24 == 0`, 40A0 idle (07/09), settled latched
   position `p` plausible, `tray_down_verified` (the vendor uncaps as a separate press; we may uncap and then continue
   if the key is still held).
2. Target: AWAY `T = limits.max_target` (the calibrated travel, default 13 600, never above `TRAVEL_CEILING`); HOME
   `T = limits.min_target` (40). `STEPS = |round(T × K) − S|` from the commanded counter (PASS_SPEC §4.3), cross-checked
   against `p` (|enc − S/K| ≤ 25). Refuse when already at T.
3. Profile: **PROFILE_SLOW** (already validated for jogs), or at most the vendor's fast park profile 850 / 28 075 867
   (≤ 248 mm/s observed). Never faster. A slower profile also shrinks the stop distance (≈ 28 mm at 248 mm/s).
4. Write the move exactly like `execute_x` (profile + length in one transfer, then 46/43/42 or 44/41/40), but do not
   wait for arrival. Enter a **hold loop at ≤ 40 ms**: read 400F, and the key/heartbeat.
5. Stop when any of these happens: released (panel: the first 0x60 after an ack; app: pointer-up); **deadman** (no
   heartbeat for `HOLD_DEADMAN` = 300 ms, existing); **focus loss** / window hidden / pointer capture lost → `release()`;
   cancel; any read error. Stop = `R 400B; W 400B=R; W R|4; W R; W R|4` (the vendor's pattern), then poll 400F until
   bit 0 (expect 0x17 within 0.15 s; timeout 0.5 s → send the stop once more → error), then `W 400B = R & ~4`.
6. If 400F reaches bit 0 without a stop (0x19), the carriage is at T. Report "travel limit".
7. After: `wait_settled`, latch, read **`0x4058` (steps made)** → `S ±= steps`, require |enc − S/K| ≤ 25 (otherwise
   abort and seek home), and check the end lies between `p` and T in the held direction. Do **not** use `arrived(m, got)`:
   a stopped move never reaches T.

Bound when the stop is lost (a crashed app or a missed write): the carriage runs to the calibrated limit and stops by
itself. That is a position every print reaches, in ≤ 2 s (13 600 counts at 7 040 counts/s plus the ramp), or slower
with PROFILE_SLOW. If a tighter bound is wanted for the app's on-screen arrows, cap each hold at `HOLD_X_MAX_MM`
(e.g. 150 mm) and start the next segment from the settled position while still held. That costs one stop-and-go per
segment instead of every 20 mm.

### 6.2 Film
1. Pre-checks as `feed_film`. Read `0x4A04` (u32) before.
2. Length: **forward** `min(MEDIA_FEED_MAX_STEPS = 28 665 (100 mm), HOLD_FEED_MAX_MM budget left)`; **reverse**
   `min(MEDIA_RETRACT_MAX_STEPS = 17 199 (60 mm), reverse budget left since the last forward feed)`. Use
   `plan_media_feed(steps, dir)`, which is the vendor's hold profile (table 800, divider 45 432 303) with a finite length.
   `y_feed_writes` is already the vendor's start sequence.
3. Hold loop at ≤ 40 ms on `0x40A0` (0x00 = feeding) and on the release/deadman/focus signals.
4. Stop: `R 40A4; W 40A4=04; R 40A2; R 40A4; W 40A4=00`, repeated once 50 ms later. Wait for 40A0 to read 0x07/0x09
   (expect 0.22 s; timeout 0.6 s → error).
5. Read 0x4A04 again. Count the **actual** steps in the forward/reverse budgets (`REVERSED_MM`). If still held when a
   segment ends naturally, start the next one (the 100 mm segment takes 3.6 s, so this is rare).
Bound when the stop is lost: at most one segment (100 mm forward / 60 mm back, and never beyond the reverse budget).

### 6.3 Tap vs hold
Keep a click as the existing discrete, precise `jog` / `feed_film` step. Start the fluid hold only when the press lasts
past ≈ 250–300 ms (panel: the key is still reported after 3–4 acknowledged polls). The vendor's "start on press" makes a
tap move 6 mm (film) to 80 mm (X), depending on timing.

### 6.4 Not needed
* The idle-motor toggling (`4A0F`, `4078..7B`) is housekeeping that runs 0.1–0.7 s after starts and ends. The film tap
  ran with none of it (proven 5.11, 5.14). Keep doing what `maint.rs` does around tray moves. Do not add it to holds.
* The auto-cap on arriving home is optional. OpenDTF's "Home & cap" already covers it.

### 6.5 Risks and what to test first (not run)
* **The X stop pattern has never been sent by OpenDTF.** It is proven only as vendor traffic (here and in CAPTURE010).
  First live test: carriage mid-travel, PROFILE_SLOW, a bounded AWAY move of 100 mm, stop after 0.3 s. Expect
  400F 0x16 → 0x17, rest well short of the target, 4058 = steps made. Then the same toward home. Hand on the power switch.
* **The film stop** (40A4 04 → 00) is likewise vendor-only. Test with a bounded 20 mm forward feed, stop at 0.2 s.
* Any other stop failure is bounded by §6.1 and §6.2, because the target is the safe limit or one segment, never open-ended.
* At 248 mm/s a hold overshoots the release by ≈ 50–70 mm (vendor). Polling at 30–40 ms and stopping in the same
  iteration halves the poll part; the 28 mm deceleration is fixed for that profile.

## 7. Proven / likely / open

| Claim | Status |
|---|---|
| Panel keys, not Colorbox; Colorbox sends only 0800/2C00 | proven |
| Event list A–F, profiles, lengths, one start per hold, no gaps | proven |
| AWAY = ⌊K(13 890 − count)⌋, HOME = ⌊K·count⌋, fast park profile, 7 040 counts/s, 0.22 s ramp | proven |
| X stop = 400B bit 2 set (no go) until 400F bit 0, then cleared; 0.141 s; ≈ 800 counts | proven (sequence/timing); "bit 2 = stop" inferred |
| 400F 0x16/0x17 after a stop, 0x18/0x19 after a natural end; bit meanings | values proven; meanings inferred |
| HOME ends by itself at count −10 with no stop write; auto-cap 1.5 s later | proven |
| Film: 0x7FFFFFFF, media profile 800/45 432 303, 8 000 steps/s, stop 40A4 04→00 ×2, 0.22 s, idle 0x07 | proven |
| Mapping to the run-sheet steps; steps 3+4 were one press; step 7 was one press | likely |
| 0x79 = the key printed "Right", 0x72 = "Left" (CAPTURE010 names swapped) | likely; confirm with the user |
| Exact stop-ramp shape; whether a lost stop write is retried by the board | open |
