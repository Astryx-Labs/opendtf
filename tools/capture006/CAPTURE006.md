# Capture 006: start-up, load ink, 3 head cleans (analysis only)

Source: `$OPENDTF_CAPTURES/006/usb-006-20261218-185055.pcap` (USBPcap, full payload)
and the control-channel tap `tap-21005/conn-1-20261218-185203.log`. Capture 005 is used for comparison.
Nothing here was taken from a vendor binary, and nothing here talked to USB. Every claim marked
*proven* is checked by `verify006.py` (`PYTHONDONTWRITEBYTECODE=1 python3 verify006.py` → **ALL PASS**,
92 checks). Notation follows `../maint_analysis/MAINT_SPEC.md`: `W a=v` write, `R a` read, K = 1.8829 X
steps per encoder count, "count" = latched `0x417C`, H = tray height in steps above its sensor.

| Fact | Value |
|---|---|
| Printer device address | **7** (descriptor VID 04b4 / PID 00f1, 18:52:09.45). Address 6 was the same printer before the unplug: idle loop only, last op 18:51:43.144 |
| First register op | 18:52:10.001. No EP 0x01 data in the whole capture |
| Clocks | pcap and tap agree within 40 ms (panel "Clean..." is +0.033…+0.039 s after each tap op `0C`) |
| End of USB capture | 18:55:07.678 (the tap runs until 18:55:15) |

Time line (tap + panel + USB):

| Time | What |
|---|---|
| 18:52:09.018 | tap `36 01` (start-up request) |
| 18:52:10.001 – 18:52:22.798 | **start-up**, ends capped (§1) |
| 18:52:29.578 | tap `1D 01`; panel "Load Ink" 29.958; pump 29.881–35.087; idle report 35.562 (§2) |
| 18:52:50.330 / 18:53:31.775 / 18:54:10.231 | tap `0C` (all three are the bare 1-byte request, no parameters) → cleans 1–3 (§3) |

---------------------------------------------------------------------------------------------------

## 0. Corrections (read first)

### 0.1 Our replayed start-up re-programs the board's flash (important)
The replay window (capture 005, 0 … 11.97 s after the first register command) **contains the vendor's
flash bookkeeping**: at +11.04 … +11.26 s there are 12 `0x40D0` commands, of which **2 are `0x40D0=0x1D`
(program)**, plus **8 192 writes to 0x5000–0x5FFF** (proven). `crates/opendtf-capture/src/startup.rs`
passes all writes through (no address filter), so a replay built with the default window writes 005's
13:17 flash image (`flash_diff.py 005`: the counter-like words at +0x004/+0x008 of both slots 0x10 and
0x30) back to the board each time it runs. Capture 006's start-up has **no** flash traffic at all, so
it is not needed. Fix: drop `0x40D0–0x40D6` and `0x5000–0x5FFF` from the script, or better, use the
segment split of §1.4.

### 0.2 PROTOCOL.md §2 (start-up)
* Step 1 "homing: X move with length 0x7FFFFFFF" is **the tray going down to its sensor (uncapping)**.
  The start-up never moves the carriage (2/2 captures: the only motor triggers are tray down, tray up).
* Step 3 "board tables: 8 192 writes to 0x5000, 40 960 read-backs, waits on 0x40D6" is **the flash
  read ×8 / program ×2 / read ×2 bookkeeping** (MAINT_SPEC §5). It is absent from 006's start-up.
* "Afterwards 0x400F = 0x13, identical to the state the vendor leaves": **wrong**. 0x13 means "tray stopped
  on its sensor" (uncapped). The vendor's start-up ends with a tray-up of 3350 (capped), `0x400F=0x19`.
* The 2.16 s wait after `W 4008=10` is **host-timed**: the board still reads 0x10, then the host writes
  `4008=11` (005: 2.159 s, 006: 2.163 s). It is not a poll.

### 0.3 MAINT_SPEC.md
1. **Phase 6 (`tray DOWN 1999`) does not always reach the sensor.** It ended 0x13 (sensor) in 2/4 cleans
   (005, 006 #1) and **0x19 (length ran out, H = 1)** in 2/4 (006 #2, #3). The vendor does not read
   `4A0C` afterwards, and the cap move (`UP 3349`) then starts from H = 1 and ends at 3350. So the
   interlock "tray up only from the sensor" is really "from H ≤ 1" (10/10 tray-ups in 006).
2. **There is a correction move after the X return** (2/4 cleans). If the settled count after the return
   is ≤ −10 (seen: −11, −10), the vendor reads `4A0C/4A0E/40C0` and moves AWAY by `floor(K × −count)`
   steps (20, 18) with the slow park profile (tab 50, div 1 817 292 157), ending at count 3–4. With −9 and
   −7 (2/4) it does nothing. Threshold between −9 and −10.
3. Total pump time of the 005 clean is **18.52 s**, not 19.5 s (0.333 + 4.104 + 8.044 + 6.043).
4. The order of "pump pulse" vs "idle motor stop" (phases 1/2) and of "flash" vs "idle motor restore"
   (phase 7) is not fixed (006 #2 stops the idle motor 1 ms before the pump pulse; 006 does the flash
   before the restore, 005 after). The host runs them from separate threads; order is irrelevant.
5. The vendor reports idle (tap `08 10`, panel "Ready") **1.2–1.9 s before it issues the cap move**, and
   ≈ 2.8 s before the head is actually capped. The same happens in the start-up.
6. Before the wipe raise (`UP 1550`) the vendor's last POS read is sometimes an in-flight value (1527,
   1303) taken during the preceding X move: it relies on `0x400F=0x19` alone. MAINT_SPEC §6.1's
   "read POS just before the tray-up" is stricter than the vendor, and should stay.
7. Settled: **the wipe lengths are fixed** (2935 and 3470 steps in 4/4 cleans from start counts −8, 2, 3, 4).
   The return is computed (`floor(K × count)`, target 0, 4/4).

### 0.4 PASS_SPEC.md / control channel
* PASS_SPEC §11 (capping = `40C0=3A` + tray length 3350, no X travel) and §12 (the start-up has no `401E`
  writes) are confirmed (0 writes to `401E/401F` in both start-ups).
* New, control channel: **S2C `14 29` f32 = carriage position in mm** (= latched `0x417C` × 25.4/720,
  167/167 frames). `14 28` codes seen: 2 start-up, 10 "Move Tray", 4 ready, 20 load ink, 21 cleaning.
  During the 2000-step pump of every clean the status reply is `08 80 01` (byte 2 = 1).
* The cut at 11.97 s in capture 005 is clean (last transfer +11.914 s, next +11.990 s), so the `0x4008`
  reply left queued at the end of our replay comes from the replay tool, not from a half-captured
  transfer. Drain EP 0x82 (read until timeout) before handing over to the idle loop.

---------------------------------------------------------------------------------------------------

## 1. Start-up (Q1)

### 1.1 Ordered sequence (006; offsets from the first register op; 005 in brackets)

| Phase | Offset | Ops | Kind |
|---|---|---|---|
| A handshake | +0.000 | `R 4004 (=01)`, `R 4008 (=11)`, idle reads (`400F=19`, `40A0=09`, `40B3=03`, `410F=3B`) | fixed |
| | +0.505 | `W 4008=15`, `W 4008=11`; `R 4ACA (=00)`, `R 4ACB (=00)` | fixed |
| | +1.019 | `R 4AC9 (=00)`; `W 416C=7B, 416D=02, 416E=12, 416F=00`; `R 4008`; `W 4008=10`; `R 4008 (=10)`; `W 4008=10` | fixed |
| | +1.04 … +3.20 | **host-timed 2.16 s**; only `400F/40A0/40B3/410F/4004` reads | fixed |
| | +3.199 | `R 4008 (=10)`; `W 4008=11` (then the 90 ms `4008=11` heartbeat) | fixed |
| B uncap | +3.240 | `R 400F (=19)`, `R 4A0C (=02)`; profile tab 400, div 85 667 973, len 0x7FFFFFFF; `R 400B`, `W 400B=R`, `R 40C0 (=3A)`, profile again, `W 40C0=38`, `W 400B=R\|4, R\|1, R` | **actuator: tray down to sensor** |
| | +3.38 → +4.72 | `400F` 10 → 12 → **13** (1.34 s); `R 4A0C==00, 4A0E==00, 40C0 (=38)`; POS = 2 [4] | |
| C head pulse + reset | +4.986 | `R 410B`; `W 4134..37 = 1`; `W 410B=R`, `W 410B=R\|0x4E`, `W 4108=0C`, `W 410B=R\|0x0E`; `W 4008=51`, `W 4008=11`, `W 4108=88` | fixed (RMW) |
| D head-board upload | +5.116 → +9.189 | `0x41C0–0x41C2` port, 4 segments `41C3 = 01, 02, 04, 08`: **78 056 ops (65 044 W, 13 012 R), identical to 005 including every read reply** | fixed |
| E register block | +9.250 | `W 4160..61=FF FF`; `W 412C..2F = CE FF 7D 00`; `R 4A0F (=20)`, `W 4A0F=20`; `W 40C3=1E, 40C6=00, 40C4=3C, 40C5=00`; `R 4A0F`, `W 4A0F=20`; `W 4078=9E, 407B=05, 4079=3C, 407A=00`; `R/W 4009 (=94)`; `R/W 40C1 (=28)`; `W 4004=01`; `R/W 400A (=52)`; `R/W 40E0 (=00)` ×2; `W 40DC=64, 40DD=00, 40DE=64, 40DF=00` | fixed |
| (005 only) | [+11.04 → +11.26] | flash: 8× `40D0=01` (read), 4096 W to 0x5000, `40D0=1D` slot 0x10, 4096 W, `40D0=1D` slot 0x30 (`40D6` busy 0x11 ≈ 90 ms each), 2× read | **never replicate** |
| F idle motor again | +10.315 [+11.39] | `W 4A0F=20`; `W 4078=9E, 407B=05, 4079=3C, 407A=00` (same values) | fixed |
| G cap | +11.272 | `R 401E (=00)` (read only); panel "Move Tray"; `R 400B`, `W 400B=R`, `R 40C0 (=38)`, profile len 3350, `W 40C0=3A`, `W 400B=R\|4, R\|1, R` | **actuator: tray up 3350** |
| | +11.47 → +12.80 [+12.55 → +13.90] | `400F` 10 → 18 → **19** (1.32 s). Panel "Ready" 18:52:22.824. Idle | |

* **No carriage move, no pump write (`401E` is only read), no `0x410B=DE`, no EP 0x01 data** (2/2 captures).
  The carriage stays where it was (count 2 in 006, 4 in 005).
* Apart from the read-modify-write values (`400B` leftover direction bit 1: c2 in 006 vs c0 in 005;
  `410B` 1E vs 00, because 006's board was not power-cycled) and the 005 flash block, **the 81 start-up
  writes are identical in 005 and 006** (proven).
* `416C–416F = 7B 02 12 00` in both captures. Both were taken on 2026-12-18, so it cannot be told whether
  it encodes a date (0x12 = 18). Treat it as a constant, but re-check it in a capture from another day.

### 1.2 Does the vendor start-up end capped?
**Yes** (2/2): tray down to the sensor at +3.4 s, tray up 3350 at +11.5 s (006) / +12.55 s (005), done
`0x400F=0x19` at +12.8 s / +13.9 s. Clean 1 later reads `4A0C=02` before its first lowering, so it was
still capped. Our replay (005, ≤ 11.97 s) stops after the uncap and before the cap, so it leaves the head
uncapped with `400F=0x13`.

### 1.3 What matters after 12 s (005)
* +12.55 s: **the cap (tray up 3350)**. This is the only step that matters.
* +11.04 … +11.26 s (inside the window!): the flash programs. Must be removed (§0.1).
* +11.39 s: idle-motor restore (`4A0F=20` + `4078` block). Already written at +10.44 s with the same
  values; harmless and optional.
* +13.9 s onward: idle loop only.

### 1.4 Split into a fixed (replayable) part and computed actuator steps: yes
Proven for both captures (`verify006.py`): the segments **[+0, +3.30 s)** and **[+4.95, +10.50 s]** contain
no write to `400B`, `40C0`, `4050–405F`, `401E/401F`, `40A4`, `4080–408F`, `40D0–40D6` or 0x5000+, and
together hold the whole head-board upload. The only actuator write between them is the tray-down
trigger. So:

```
R1  replay [+0, +3.30 s)      handshake, incl. the host-timed 2.16 s hold (replay it as a sleep)
A1  tray_down()               computed (§5.1), replaces the vendor's trigger at +3.35 s
R2  replay [+4.95, +10.50 s]  410B pulse + 4008/4108 reset, head-board upload, register block, idle motor
    (410B is read-modify-write: the captured values assume the capture's 410B; rewrite them as
     R, R|0x4E, R|0x0E, or accept that they come out as the capture's values: 0x00 → 00/4E/0E)
--  nothing from (+10.50 s, end]: no flash, no captured cap
A3  cap(): tray_up(3350)      computed (§5.1, §5.2)
```

### 1.5 Flash writes in capture 006 (never replicate)
8× `40D0=1D` in 4 pairs (load ink 18:52:35.380/.472, clean 1 18:53:25.066/.160, clean 2
18:54:06.559/.656, clean 3 18:54:45.098/.193), 40× `40D0=01`, 32 768 writes to 0x5000–0x5FFF (proven).
`flash_diff.py` shows what changes: two counter-like words (+0x004: 4657 → 4660 → 4661 → 4662; +0x008)
and a trailing check word. None in 006's start-up.

---------------------------------------------------------------------------------------------------

## 2. Load ink, op `1D 01` (Q2)

```
18:52:29.578  tap C2S 1D 01; reply 1D at 29.829; panel "Load Ink" 29.958; status 08 00 at 30.434
18:52:29.881  R 401F (=00) ; W 401E=02, 401F=00                         ; pump ON (401E read =00 at 23.073)
18:52:29.939  R 4A0F (=20) ; W 4A0F=00 ; W 4078=00, 407B=00, 4079=00, 407A=00   ; idle motor stop
              ~5.15 s: idle polling only (400F=19, 400D=60, 4008=11, POS=2)
18:52:35.087  R 401E (=02) ; W 401E=00, 401F=00                         ; pump OFF  -> on-time 5.206 s
18:52:35.212  R 401E (=00) ; W 401E=00, 401F=00                         ; second OFF (redundant)
18:52:35.243  panel "Ready"; 35.357–35.565 flash read/program/read (skip)
18:52:35.988  R 4A0F (=00) ; W 4A0F=20 ; W 4078=9E, 407B=05, 4079=3C, 407A=00   ; idle motor restore
              status 08 10 (idle) at 35.562
```
* **One pump run of 5.206 s, with the head capped** (H = 3350 from the start-up cap; no tray move between
  the start-up and clean 1, and clean 1 reads `4A0C=02` before lowering). Carriage at count 2 throughout.
* No tray move, no X move, no `410B=DE`, no head-board traffic, no EP 0x01 data (proven). The nominal
  time is ≈ 5 s plus host latency (the other pump runs overshoot by 30–120 ms); 5.2 s is the measured
  write-to-write time.
* So "load ink" is a longer version of the clean's capped pulse (0.33 s): suction through the sealed cap
  to pull ink into the head. The `01` byte of the request is not decoded (only one value seen).

---------------------------------------------------------------------------------------------------

## 3. The three cleans vs capture 005 (Q3)

All four cleans (006 #1–#3, 005) have the same phases, tray lengths, X lengths and constants
(`cleans.py`, `verify006.py`). Differences: pump on-times within ±0.1 s, the X start position (it
carries over from the previous clean), the conditional correction move, and the 1999 lowering ending
on the sensor or 1 step above it.

| Phase (panel %) | 006 #1 | 006 #2 | 006 #3 | 005 |
|---|---|---|---|---|
| start count | 2 | −8 | 3 | 4 |
| 1 pump, capped (12.5) | 0.330 s | 0.341 s | 0.329 s | 0.333 s |
| 2 idle motor stop, soak (25) | 4.17 s | 4.15 s | 4.20 s | 4.25 s |
| 3 tray DOWN sensor (37.5) | 0x13, 1.33 s | 0x13, 1.33 s | 0x13, 1.34 s | 0x13, 1.33 s |
|   X AWAY 2935 (wipe start) | → 1563 | → 1554 | → 1564 | → 1572 |
|   tray UP 1550 (wiper) | 0.75 s | 0.77 s | 0.79 s | 0.75 s |
|   X AWAY 3470 (wipe, `40C0=3A`) | → 3412 | → 3402 | → 3413 | → 3414 |
|   tray DOWN sensor ("Move Tray") | 0x13, 0.78 s | 0x13, 0.78 s | 0x13, 0.78 s | 0x13, 0.74 s |
|   X HOME `floor(K×count)` | 6424 → −9 | 6405 → −11 | 6426 → −10 | 6428 → −7 |
|   correction AWAY (tab 50) | none | 20 → 3 | 18 → 2 | none |
| 4 pump, tray at sensor (50/62.5) | 4.013 s | 4.033 s | 4.033 s | 4.104 s |
| 5 tray UP 2000 (75) | 0.91 s | 0.88 s | 0.87 s | 0.89 s |
|   pump + `410B=DE` | 8.079 / 8.067 s | 8.037 / 8.035 s | 8.054 / 8.050 s | 8.044 / 8.042 s |
| 6 tray DOWN 1999 (87.5) | 0x13 (H 0) | **0x19 (H 1)** | **0x19 (H 1)** | 0x13 (H 0) |
|   pump, tray down | 6.033 s | 6.117 s | 6.040 s | 6.043 s |
| 7 idle motor restore; cap UP 3349 (100) | H 3349 | H 3350 | H 3350 | H 3349 |
| total pump | 18.455 s | 18.527 s | 18.456 s | 18.524 s |
| pump on → cap done | 37.31 s | 36.79 s | 37.14 s | 37.17 s |

* **Tray heights** (proven by bookkeeping, 4/4): 3350/3349 capped at start → 0 → **1550 wipe** → 0 →
  **2000** → 0 or 1 → **3349/3350** capped. 1900 is only used by print jobs (PASS_SPEC §2).
* **X wipe positions** (4/4): wipe start 1554–1572 counts (fixed 2935 steps from home), sweep end
  3402–3414 (fixed 3470 steps), all at the slow profile tab 400, div 85 667 973. The sweep runs with
  `40C0=3A` (left over from the tray raise).
* **MIC block** (4/4, identical): `412C=0x0019FFCE`, `4120=0x6234`, `4124=4126=0x0024`, `4150..415B = 87 f9
  23 ff 00 52 00 81 00 53 00 80`, `4160=0xFFFF`, `4128=0x7F28`, `4130=0`, `4134=1`; `W 410B=R|0x10` twice,
  `W 410B=DE`. During DE `410F` bit 0 reads 0 (0x0A/0x1A/0x2A) and `400A`/`40E0` are never written:
  no firing.
* **Idle motor `4A0F`/`4078–407B`**: stopped at the start (`4A0F=00`, `4078..7B=0`) and restored
  (`4A0F=20`, `9E 05 3C 00`) at the end of every clean, and around load ink. 006 adds nothing about what
  it drives. It is not tied to the pump (either order, 1 ms apart).
* **Status values polled during cleans**: `400F` 10/12/13/18/19; `4A0C` 02/00; `4A0E` always 00; `40C0`
  38/3A; `400B` leftover 40/42/C0/C2; `401E` 00/02, `401F` 00; `410B` 1E/DE (005: 10/DE); `410F` 0A, 0B,
  1A, 1B, 2A, 2B, 3B (bits 4–5 vary with X motion, bit 0 is 0 during DE); `400D` 60; `4008` 11; `40A0` 09;
  `40B3` 03; `4A0D` 00; `4A0F` 20/00. No new register appears.
* **Panel %** as in MAINT_SPEC §2, plus "Move Tray" while the wiper is lowered after the sweep.

### 3.1 MAINT_SPEC claims, checked against 006
| MAINT_SPEC claim | 006 |
|---|---|
| `400B` bit-7 triggers move the tray, never X | confirmed (tray moves never change POS) |
| 0x38 = down to sensor (0x13), 0x3A = up by length (0x19), `4A0C` bit 1 | confirmed; plus 0x38 with a finite length can end 0x19 (§0.3.1) |
| phase order, X lengths 2935/3470, return `floor(K×count)` | confirmed 3/3 |
| pump times 300/4000/8000/6000 ms + latency | confirmed (0.329–0.341, 4.013–4.104, 8.037–8.079, 6.033–6.117) |
| total pump 19.5 s | **wrong: 18.52 s** (006: 18.46–18.53 s) |
| phase 6 lowering "stopped on the sensor before the length ran out" | only 2/4 (§0.3.1) |
| clean ends at 3349 | 3349 or 3350 |
| interlock "tray up only from the sensor" | from H ≤ 1 |
| X moves only with tray at sensor, except the sweep at 1550 | confirmed (11/11 X moves in 006) |
| no correction move | **wrong**: conditional correction (§0.3.2) |
| wipe lengths fixed or derived? (open) | **fixed** |
| cap sealed at 1900/2000? (open) | **still open**. Weak hint: load ink, the vendor's deliberate "draw ink" operation, pumps at 3350, not 2000 |
| "strong clean" differs? (open) | **not captured**: the three requests are all the bare `0C` and the three cleans are the normal clean |

---------------------------------------------------------------------------------------------------

## 4. Safety facts (Q4)

* **Pump** (13 runs in 006, 4 in the 005 clean): longest single run **8.079 s** (clean phase 5); load ink
  5.206 s; per operation: clean **18.46–18.53 s** (005: 18.52 s), load ink 5.21 s, start-up 0. The pump is
  never on while a motor moves (proven, 006 and 005 clean). Every on has an off. No pump status exists;
  the vendor reads `401E/401F` before switching on and before switching off, and after load ink it
  writes the off twice.
* **Carriage positions reached** in 006: **−18 … 3413 counts** (839 POS reads). Commanded maintenance
  targets: home 0, wipe start ≈ home + 1559, sweep end ≈ wipe start + 1843. The start-up and load ink never
  move X.
* **Interlocks the vendor respects** (proven over all 11 X moves and 10 tray-ups in 006, and the 005
  clean):
  * every X move with the tray at the sensor (H = 0), except the 3470-step sweep at H = 1550;
  * every tray-up from H ≤ 1, with the carriage at home (count −8 … 4), except the wipe raise at
    1554–1579;
  * every next actuator waits for `400F` bit 0; the pump only runs with all motors stopped;
  * the tray is lowered to the sensor before the carriage leaves home and before it returns.
* **What is read around each actuator** (`around.py`):
  * tray down from a raised tray: `R 4A0C (=02), 4A0E, 40C0` before; after `400F=0x13`:
    `R 4A0C==00, 4A0E==00, 40C0 (=38)`. The 1999 lowering in phase 6 is not checked at all;
  * tray up: `R 400B, 40C0` only; after: nothing (only the clean-1 wipe sweep is followed by `4A0C=02`);
  * X move: `R 4A0C/4A0E/40C0` (after a tray-down) and `R 400B`; POS during and after; correction:
    `R 4A0C/4A0E/40C0` first;
  * pump on/off: `R 401E, 401F`;
  * `410B=DE`: `R 410B` before entering and before leaving.
  * The vendor does **not** re-check the carriage position after the wipe-start move before raising the
    wiper (§0.3.6), and never checks the carriage before the start-up cap.

---------------------------------------------------------------------------------------------------

## 5. Implementable spec

### 5.1 Primitives (from MAINT_SPEC §6.1, corrected)
* `tray_down()`: `4050=400, 405C=85667973, 4054=3600`, `40C0=38`, `400B=C0, C4, C1, C0`; wait for `400F`
  bit 0 (≤ 3 s; vendor 0.74–1.35 s); require `400F==0x13`, `4A0C&2==0`, `4A0E==0`, else ABORT. H = 0.
  Use it for every lowering, including phase 6 (the vendor's 1999-step lowering may stop 1 step short).
* `tray_up(h)`: require `400F` bit 0, H == 0 (`4A0C&2==0` read just before), a fresh latched POS with
  |count| ≤ 15, or h == 1550 and 1540 ≤ count ≤ 1590; h ∈ {1550, 2000, 3350}. Profile + `4054=h`,
  `40C0=3A`, `400B=C0, C4, C1, C0`; wait `400F==0x19` (≤ 2.5 s; vendor 0.75–1.35 s); require `4A0C&2`. H = h.
* `x_move(steps, dir, profile)`: require H == 0 (or H == 1550 for the sweep only). `400B=40`, `4AE0=00`,
  tab, divider and length written every time, then `46/43/42` (AWAY) or `44/41/40` (HOME); wait `400F`
  bit 0 (≤ 4 s); then latched POS.
* `pump(ms)`: `R 401E`; `401E=02, 401F=00`; sleep; `401E=00, 401F=00`; `R 401E==00`. ms ≤ 8100, total per
  operation ≤ 20 s, guard object switches it off on every exit path (PASS_SPEC §12).
* `idle_motor_stop()`: `R 4A0F; W 4A0F=00`, `4078=00, 407B=00, 4079=00, 407A=00`.
  `idle_motor_restore()`: `W 4A0F=20`, `4078=9E, 407B=05, 4079=3C, 407A=00`.
* `cap()`: = `tray_up(3350)` with the home check. `uncap()` = `tray_down()`.

### 5.2 (a) Start-up = fixed replay + computed steps
```
S0  pump_off()                                    ; ours (the vendor only reads 401E)
R1  fixed handshake (§1.1 phase A), incl. the 2.16 s host-timed hold, then 4008=11
A1  R 4A0C ; tray_down()                          ; vendor: 0x7FFFFFFF, 1.34 s from 3350
R2  fixed: 410B pulse (R, R|4E, 4108=0C, R|0E), 4008=51, 4008=11, 4108=88;
    head-board upload (78 056 ops; every read reply must equal the capture's, else ABORT);
    register block (§1.1 E); idle_motor_restore()
    (005 window: +4.95 … +10.50 s, nothing after it)
--  NO flash commands (40D0–40D6, 0x5000+)
A3  latch POS; if |count| > 15: do not cap, report "carriage not at home" (the vendor never moves X here)
    else cap()                                     ; vendor: 1.32–1.35 s, 400F=0x19
S9  drain EP 0x82; idle loop (4008=11 heartbeat, 4108 00/08 latch); expect 400F=0x19, 4A0C=02, 400D=60
```
End state = the vendor's (capped, `400F=0x19`), in ≈ 12.8 s.

### 5.3 (b) Load ink
```
pre: start-up done; 400F==0x19 (no motor busy); 400F & 0x24 == 0; 400D == 0x60;
     capped: 4A0C&2 != 0 and H == 3350 (else cap() first); carriage |count| <= 15
1  pump on (401E=02, 401F=00)
2  idle_motor_stop()
3  wait 5000 ms (vendor 5.206 s write-to-write; never more than 5300)
4  pump off, R 401E==00 (the vendor writes the off twice, 125 ms apart: do the same)
5  idle_motor_restore()
   (vendor flash bookkeeping: skip)
```

### 5.4 (c) Head clean (vendor-equivalent, with the corrections)
```
pre: 400F bit 0, 400F & 0x24 == 0, 400D == 0x60, latched |count| <= 15, capped (H = 3350) or H = 0
1  (12.5 %) if H == 3350: pump(300)                       ; capped suction pulse
2  (25 %)   idle_motor_stop(); sleep 4000
3  (37.5 %) R 4A0C/4A0E/40C0; tray_down()
            x_move(2935, AWAY, tab 400 / div 85667973)      ; check count 1540..1590
            tray_up(1550)                                    ; wiper up
            x_move(3470, AWAY, same profile)                 ; the wipe; check count 3380..3430
            tray_down()                                      ; "Move Tray"
            x_move(floor(K*count), HOME, same profile)       ; count read after 400F bit 0
            settle 0.2 s, latch POS; if |count| >= 10:
               R 4A0C/4A0E/40C0; x_move(floor(K*|count|), AWAY if count < 0 else HOME,
                                        tab 50 / div 1817292157)   ; vendor: -11 -> 20, -10 -> 18
            require |count| <= 15
4  (50 %)   pump(4000)                                       ; tray at sensor: empties the cap
5  (75 %)   tray_up(2000); pump on; MIC block (§3: 412C=0x0019FFCE, 4120.., 4150.., 4160, 4128=0x7F28,
            4130=0, 4134=1; 410B=R|0x10 twice; 410B=DE); sleep 8000;
            R 410B; 4134=1; 410B=5E, 5E; 4108=0C; 410B=1E; pump off;
            R 410B; 4134=1; 410B=1E, 5E; 4108=0C; 410B=1E
6  (87.5 %) tray_down(); pump(6000)
7  (100 %)  idle_motor_restore(); cap()                      ; report idle only after the cap is done
```
Worst case: 18.3 s nominal pump time (≤ 8.1 s per run), X within −15 … 3430 counts, tray ≤ 2000 except
the final cap at home. Light variants: MAINT_SPEC §6.3 still applies (L0 = phase 3 + cap).

---------------------------------------------------------------------------------------------------

## 6. Proven vs guessed

| Claim | Status |
|---|---|
| Printer = device 7; start-up 18:52:10.001–18:52:22.798; ends capped (2/2 captures) | proven |
| Start-up has no X move, no pump write, no DE; 2 tray moves (down to sensor, up 3350) | proven 2/2 |
| Head-board upload identical in 005 and 006 (78 056 ops incl. replies); other start-up writes identical except RMW | proven |
| The 005 replay window contains 2 flash programs + 8 192 window writes; replay code does not filter them | proven (capture); code read |
| Fixed segments [0, 3.30) and [4.95, 10.50] s hold no actuator or flash writes | proven 2/2 |
| 4008 hold 2.16 s is host-timed | proven 2/2 |
| `416C–F = 7B 02 12 00` is constant | same in 2/2, both from the same day: open |
| Load ink = one 5.206 s pump run, capped, idle motor stopped, no motion | proven (1 sample); nominal 5000 ms guessed |
| Clean phases/lengths/constants identical in 4/4; pump times; tray heights; X positions | proven |
| Correction move rule (≤ −10 → `floor(K×−count)` AWAY, slow park profile) | proven 2 corrected + 2 not; threshold between −9 and −10; positive side never seen |
| 1999 lowering ends 0x13 or 0x19 (H 1) | proven (2 + 2) |
| Wipe lengths fixed | proven 4/4 (start counts −8 … 4) |
| `14 29` = carriage mm | proven 167/167 |
| Cap sealed at 2000 / 1900 | open (USB cannot tell) |
| "Strong clean" | not captured |
| `4A0F/4078` = idle-running motor; `410B=DE` = non-firing micro-vibration | hypotheses (unchanged) |
| Flash words +0x004/+0x008 are counters | guess |

## Scripts (all import `ops.py` from this directory; run with `PYTHONDONTWRITEBYTECODE=1`)

| File | Purpose |
|---|---|
| `ops.py` | Capture parser: device auto-detected from the VID/PID descriptor (006 → 7), `ops005()` for capture 005 (device 4). Cache in `$TMPDIR`. `OPENDTF_PCAP`, `OPENDTF_PCAP005`, `OPENDTF_DEV` override |
| `cleans.py` | Structured view of each operation (start-ups, load ink, cleans): pumps, tray moves with H, X moves with counts, DE, idle motor; `--polls` lists every status value read |
| `around.py` | Reads right before / after each actuator command |
| `flash_diff.py` | What each flash program changes (`005` for the 005 start-up). Analysis only |
| `trace.py`, `motor_cmds.py`, `panel.py`, `flash.py`, `sem.py` | Copies of the maint/pass tools, pointed at this `ops.py` |
| `verify006.py` | Re-checks every proven claim above (92 checks) |
