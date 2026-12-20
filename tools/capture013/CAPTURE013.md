# Capture 013: Power ink flushing (analysis only)

Source: `$OPENDTF_CAPTURES/013/usb-013-20261220-122603.pcap` (USBPcap, full payload, printer = USB device **20**),
`tap-21005/conn-1-20261220-122932.log` + `conn-1.c2s.bin`, `NOTES.txt`, `RUNSHEET.md`. No print, no normal clean.
Nothing here came from a vendor binary, and nothing here talked to USB. Every claim marked *proven* is checked by
`verify013.py` (`OPENDTF_CAPTURES=… PYTHONDONTWRITEBYTECODE=1 python3 -I verify013.py` → **ALL PASS**, 13 checks,
about 2 s; check 3.1 [012] compares with capture 012 and is skipped without it). Times are the PC clock (UTC−6).
Notation as in `../maint_analysis/MAINT_SPEC.md`.

| Fact | Value |
|---|---|
| Command | Colorbox → driver: **one 21005 frame `0C 01`** (payload-free) at 12:30:21.005; reply `0C 00` (proven 1.1) |
| Driver state | `14 28` = **21.0** (the cleaning state of CAPTURE006) for the whole run, one 10.0 "Move Tray"; panel "Clean..." 0 → 100 % in **10 %** steps (proven 1.2, 1.3) |
| What it is | **a normal head clean with a 5 s capped suction and an 8.3 s soak in front of it** (proven 2.1–2.3, 3.1) |
| Pump | 5.033 + 0.331 + 4.108 + 8.115 + 6.103 = **23.69 s** (normal clean 18.5 s) (proven 2.2) |
| Duration | `0C 01` → cap trigger 49.66 s (normal clean ≈ 37 s) (proven 2.7) |
| Firing | none: no EP 0x01 data, no arm, no fire enable (proven 0.2, 2.4) |

## 1. USB sequence (Q1) (proven 2.1–2.7; `python3 -I maint13.py`)

Start state: capped (tray up 3350 at 12:29:37 by Colorbox's start-up, no tray or X move since), carriage at count 3.

| Time | % | Step | Ink-relevant timing |
|---|---|---|---|
| 12:30:21.424 | 10 | **pump on, head capped** (tray 3350) | **5.033 s** (12:30:21.424 → 26.457) |
| 12:30:21.956 | | idle motor stop (`4A0F=00`, `4078..7B=0`), 0.53 s into the pump | |
| 12:30:26.46 | 20 | **soak, capped, pump off** | **8.33 s** |
| 12:30:34.788 | 30 | pump on, capped (= clean phase 1) | 0.331 s |
| 12:30:35.12 | 40 | soak, capped (= phase 2) | 4.14 s to the uncap trigger |
| 12:30:39.26 | 50 | tray down to the sensor; X away 2935 (400 / 85 667 973) → 1571; tray up 1550; **wipe** X away 3470 → 3413; tray down ("Move Tray"); X home-ward 6426 → −8 (= phase 3) | |
| 12:30:48.360 | 60–70 | pump, tray at the sensor (drain, = phase 4) | 4.108 s |
| 12:30:52.83 | 80 | tray up 2000, pump on + head block (`412C=0x0019FFCE`, `4128=0x7F28`, `4130=0`, `4134=1`, `410B=DE` … 8.111 s … `5E`, `1E`) (= phase 5) | 8.115 s |
| 12:31:01.97 | 90 | tray down (1999); pump, tray at the sensor (drain, = phase 6) | 6.103 s |
| 12:31:09.04 | 100 | flash read ×8 + program ×2 (`40D0=1D`, vendor bookkeeping, **never replicate**); idle motor restore (12:31:09.488); cap: tray up 3349 (12:31:10.66) (= phase 7) | |

* No new register, no new tray height (3350 / 1550 / 2000 / 1999 / 3349) and no new X move. The carriage stays in
  [−9, 3414] counts; it ends at −8 (no trim move, as in the standalone clean of capture 005).
* There is no firing ("spit"): no EP 0x01 data, the fire enables `400A`/`40E0` are not written. The head block is
  the same non-firing `410B=DE` block as in the normal clean.

## 2. Versus OpenDTF's head cleaning (Q2)

`MaintOp::Clean` → `Printer::clean` → `clean_inner` (`crates/opendtf-usb/src/maint.rs`) implements MAINT_SPEC §2:
idle-motor stop, `pump(300)` capped, soak 4 s, uncap, wipe, return, `pump(4000)`, `tray_up(2000)` + `pump_mic(8000)`,
tray down, `pump(6000)`, idle-motor restore, cap. The power flush is **exactly that sequence with two extra steps in
front**: a **5 s pump with the head capped**, then an **8.3 s capped soak** (the idle-motor stop happens during the
first pump instead of after the 0.3 s pulse). Everything after that, including the pump times (0.33 / 4.1 / 8.1 /
6.1 s), the wipe lengths, tray heights and the head block constants, is the same (proven 2.1–2.4; the clean of 005
had 0.333 / 4.104 / 8.044 / 6.043 s). So "power" = a long suction through the sealed cap, not longer drains and not a
different wipe.

## 3. Versus capture 012's mid-print maintenance (Q3)

Related, not the same: from the 0.33 s capped pump onward, the power flush and capture 012's mid-job pause are step
for step the same head clean (pumps within 0.11 s, same wipe, tray and head block; proven 3.1 [012]). The mid-job
clean has no 5 s pump and no 8.3 s soak, parks and caps first because it starts from printing, keeps the idle motor
stopped (it already is in a job), trims X to 0 and ends tray-down to resume printing instead of capping. The panel
and state differ too: 012 kept "Print 68.70 %" and state 14.0, the flush shows "Clean..." and state 21.0.

## 4. Safe recipe for OpenDTF (Q4)

`MaintOp::PowerFlush` ("Power ink flush", ≈ 50 s, ≈ 24 s of pump), built only from existing primitives:

```
pre:  precheck() as for Clean; carriage at rest within ±15 counts of home; tray capped (4A0C bit 1 = 1, H = 3350),
      otherwise refuse (do not run the 5 s pump unless capped)
1     idle_motor_stop()
2     pump(5000) capped                               ; the vendor's 5.03 s (proven, 1 sample)
3     hold 8300 ms                                    ; capped soak (proven)
4..   clean_inner from its capped pulse on: pump(300), hold 4000, lower, wipe 2935 / 1550 / 3470, tray_down,
      return_home, pump(4000), tray_up(2000) + pump_mic(8000), tray_down, pump(6000), idle_motor_restore, cap
```

| Item | Value | Confidence |
|---|---|---|
| Sequence and order | as above | proven (one run) |
| Extra capped pump / soak | 5000 ms / 8300 ms | proven (5.033 s / 8.33 s on USB) |
| Pump limits | each run ≤ 8 100 ms (unchanged); **total ≤ 24 000 ms for this op only** (23.69 s observed; `PUMP_MAX_TOTAL_MS` = 20 000 would refuse it) | proven value; the budget is our limit |
| Panel | "Clean..." 0–100 % in 10 % steps, as the vendor (optional) | proven |
| Flash | none (skip the 40D0 read/program block) | rule |
| Pump off on every exit | `Maint::run` already calls `pump_off_io` on every path; keep it | rule |
| What it does to the head | strong suction through the sealed cap (more ink to waste); cap seal at 3350 is from MAINT_SPEC (user saw it capped) | inferred |

Add a confirm dialog that warns about waste ink (the run sheet's own warning) and refuse a second power flush within a
few minutes (our choice, not vendor data). Simulator: extend `maint/sim.rs` so a 5 s capped pump is allowed only in
this op.

## 5. Proven vs inferred vs open

| Claim | Status |
|---|---|
| `0C 01` on 21005 starts it; state 21.0; panel 10 % steps | proven |
| Sequence = 5 s capped pump + 8.3 s soak + the normal clean | proven (one run) |
| No firing, no new registers or heights; flash bookkeeping at the end | proven |
| Same core as capture 012's mid-job clean | proven [012] |
| Whether `0C 00` (or another value) is Colorbox's normal clean command | open (no normal clean from Colorbox captured) |
| Whether the 5 s pump scales with an option (strength / colors) | open (defaults only) |

## Scripts (run with `OPENDTF_CAPTURES=<captures dir> PYTHONDONTWRITEBYTECODE=1 python3 -I …`)

| File | Purpose |
|---|---|
| `maint13.py` | Points `../capture011/cap011.py` at capture 013; event list (via `../capture012/bidi12.py`) and panel text |
| `verify013.py` | Re-checks every proven claim (13 checks) → ALL PASS |
