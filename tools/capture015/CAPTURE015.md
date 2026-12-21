# Capture 015: power-on with Colorbox ("Machine is clearing action")

Source: `captures/015/startup.pcap` (USBPcap, full payload, printer = USB address **30**, 04B4:00F1) and `NOTES.txt`
(timeline from the vendor driver's text log). Analysis only: nothing here talked to USB, nothing came from a vendor
binary. Times are seconds after the first packet (13:21:44.038 PC clock). The driver log and the pcap agree within
~2 ms (log "clearing" first line 11.202 s, the first `4004=0A` read 11.204 s). Notation: `R a=v` read reply,
`W a=v` write.

Reproduce: `tools/capture011/cap011.py` parses this pcap unchanged (`configure('015', 30)`, then set
`PCAP` to `startup.pcap`, since the file is not named `usb-015-*.pcap`). 153 167 register ops: 75 111 W, 60 378 R,
17 667 Q.

## 1. The signal the vendor waits on: `0x4004`

**`0x4004` is the printer's init-state register.** The driver's "Machine is clearing action" lines are exactly the
reads of `0x4004 = 0x0A`; "InitializeDone" is the first read of `0x00` after that.

| Time (s) | `0x4008` | `0x4004` | `0x400F` | Event |
|---|---|---|---|---|
| 0.623 | 0x01 | 0x00 | 0x10 | first register read after enumeration |
| 0.62–10.69 | 0x01 | 0x00 | 0x10 | the driver polls `4008` every 0.11 s (and a 1 s status group) |
| **10.694** | **0x11** | 0x00 (10.707) | 0x10 | the board sets `4008` bit 4 by itself (no host write yet) |
| **11.204** | 0x11 | **0x0A** | 0x10 | clearing starts (log: first "clearing" 11.202) |
| 11.2–55.57 | 0x11 | 0x0A (116 reads) | 0x10/0x19/0x18/0x12 | printer's own init; the driver only reads |
| 55.573 | 0x11 | 0x0A | (0x10 at 55.53) | last "clearing" (log 55.571) |
| **56.169** | 0x11 | **0x00** | (0x10 at 55.53) | clearing done (log InitializeDone 56.194) |
| 56.198 | | 0x00 | | the vendor start-up begins (29 ms later) |
| 56.556 | 0x11 | 0x00 | **0x19** | first status group after the end |
| 66.021 | | **W 0x01** | 0x13 | the host writes `4004=01` at the end of its start-up |

* **During clearing, `0x4004` reads 0x0A on every read and nothing else changes it.** Poll interval: median 0.41 s
  (two pollers), max 0.64 s. The end is `0x0A → 0x00`; the vendor needs no other condition: it started writing
  29 ms after the first `0x00`, without reading `0x400F` in between (its last `400F` was 0x10).
* **`0x4008` bit 4 (0x01 → 0x11) marks the board coming up**, 10.7 s after enumeration. Before it, `4004` is 0x00
  too, and once in the 0.5 s between the two changes (10.707 s: `4008=11`, `4004=00`, `400F=10`). So `4004=00`
  alone is not "done". It means done only with `4008` bit 4 set and after that window.
* **`0x4004` values seen:** 0x00 (booting, or init done), 0x0A (clearing), 0x01 (written by the host at the end of its
  start-up; also read as 0x01 on an already started printer in CAPTURE006 phase A). Meaning *likely*, from this one
  power-on.
* **It is not the register our logic reads.** `needs_startup` reads `0x400F` and `0x40C0`. The vendor never reads
  `40C0` before 59.087 s (then 0x3A). And `0x400F` is not a reliable "done" signal (below).

### `0x400F` during clearing (why the 20 s idle rule is fragile)

| `400F` | first–last read (s) | |
|---|---|---|
| 0x10 | 0.73–12.87 | power-on |
| **0x19** | 13.89–17.96 | idle-looking, but clearing (`4004=0A`) |
| 0x10 / 0x18 | 18.96–22.00 | moving |
| **0x19** | 23.01–28.07 | idle-looking |
| 0x18 / 0x10 / 0x12 / 0x18 / 0x10 | 29.08–38.22 | moves; 0x12 (tray at its sensor) at 33.12; `40B3` 0x09 from 29.08 to 34.14 |
| **0x19** | **39.23–53.50** | **14.3–16.3 s idle-looking.** `410F` bit 0 clear (0x1A) from 40.24 to 48.40 s (8.2 s): the pump / head-block state CAPTURE006 saw during a clean |
| 0x10 | 54.52–55.53 | |
| 0x19 | 56.56– | after `4004=00` |

`0x19` (which `needs_startup` calls Started) is read for up to ~16 s in a row **while the printer is still
clearing, with its pump running**. The 20 s rule only held here by ~4 s. And with 3 s checks it can miss the 0x10
blip at 54–56 s, so the idle run could have counted from ~39 s. `0x40C0` is not read by the vendor during clearing.

## 2. Timeline

| Phase | Start → end (s) | Duration |
|---|---|---|
| Enumeration (device descriptor reads) | 0.000 → 0.621 | 0.62 s |
| Board boot: driver waits for `4008` bit 4 | 0.623 → 10.694 | 10.07 s |
| Gap to clearing | 10.694 → 11.204 | 0.51 s |
| **Printer's own init ("clearing", `4004=0A`)** | 11.204 → 56.169 | **44.97 s** |
| Vendor start-up: handshake + authentication pauses | 56.169 → 59.086 | 2.92 s |
| Tray down to the sensor (`400F` 0x10 → 0x12 → 0x13) | 59.086 → 60.431 | 1.35 s |
| Head-board pulse (`410B`), resets, pause | 60.431 → 60.887 | 0.46 s |
| Waveform upload, banks 1 / 2 / 4 / 8 | 60.887 → 65.949 | 1.29 / 1.24 / 1.08 / 1.23 s, **5.06 s** |
| Register block E (`4160`, `412C`, `4A0F`, `40C3..C6`, `4078..7B`, `4009`, `40C1`, **`4004=01`**, `400A=52`, `40E0`, `40DC..DF`) | 66.015 → 66.023 | 8 ms |
| Ready (log `UpdateMachStatu2Ready`) | 66.343 | |
| Board memory read (`40D0..40D6` commands, `0x5000..` reads) | 66.456 → 66.677 | 0.22 s |
| White ink loop on (`R 4A0F=20`, `W 4A0F=20`, `4078..7B`) | 66.967 (log `HeadProtect_S1` 66.963) | |
| Tray up 3350 = cap (`4054..57=3350`, `40C0=3A`, `400B=C4,C1,C0`) | 68.118 → 0x19 by 69.459 (0x18 at 69.349) | **1.24–1.34 s** |

Power-on to Ready 66.3 s; the vendor start-up proper (from the end of clearing to the end of the upload) 9.78 s.

### Does the vendor's start-up match the built-in one?

* **Order: yes.** Every write from 56.169 s to the end of bank 8 matches `startup_m1630::PROGRAM` in order
  (first 43 writes identical). One difference is timing noise: the vendor's background position poll
  (`4108=00,08` + `417C` read) ran once less. The pauses match within a few ms. 56.200→56.713 took 513 ms
  (ours 504). 56.737→58.914 took 2.18 s (ours 2.05 s across the authentication sleeps).
* **`0x410B` values differ.** After this power cycle `R 410B = 0x1E`. The vendor wrote `1E, 5E, 1E` (read-modify-
  write: R, R|0x4E, R|0x0E, as CAPTURE006 phase C says). The built-in hard-codes `00, 4E, 0E`, so it clears bit 4
  (0x10, the pass direction bit in CAPTURE009). Probably harmless, since jobs set it. But it is not the vendor's
  behavior on this board.
* **The built-in start-up stops before block E.** The vendor sends block E 66 ms after the last bank. It includes
  `4A0F=20` + `4078..7B` (the white ink loop) and `4004=01`. **`4A0F` reads 0x00 after power-on (66.020 s)**, so
  the white ink loop is off until the host turns it on. Also, the log line "open white ink loop" lines up exactly
  with the `4A0F=20` + `4078..7B` writes. That makes the "idle motor" in CAPTURE006 and PASS_SPEC the **white ink
  circulation**. OpenDTF writes it only at a job end, after a clean or after load ink (`IDLE_RESTORE`), so after
  an OpenDTF start-up the white ink does not circulate until then.
* **Upload speed:** vendor 1.08–1.29 s per bank (3 transfers per byte: 13 042 single-op, 13 008 two-op and
  13 008 three-op transfers, the same packing as our standard start-up). Ours: 0.82 s standard, 0.28 s fast.
  Already faster; no change needed.

## 3. A safe "printer finished its own init" condition

Proposed, replacing the 20 s idle wait (`STARTUP_IDLE`):

```
done = (R 4008 & 0x10) != 0          // board up (set at 10.69 s here)
    && R 4004 in {0x00, 0x01}         // not 0x0A "clearing"; 0x01 = already started by a host
    && R 400F in {0x13, 0x17, 0x19}   // needs_startup == Started (as today)
    && (R 410F & 0x01) != 0           // not in the pump / head-block state (0x1A seen 40.24–48.40)
on two consecutive checks >= 1 s apart; any 4004 = 0x0A, or any other 4004 value, resets the count (Busy).
```

* In this capture it first holds at 56.556 s and is confirmed at the next check (~57.6 s), 1.4 s after the vendor
  started. Today's rule gives somewhere between ~59 s (blip missed) and ~77–80 s (blip seen, then 20 s idle). The
  bigger win is the common case in `startup.log`: the app opens an already initialized printer, today waits
  21.6 s, and with this rule waits ~1–2 s.
* The 0.5 s window at 10.7 s (`4004=00`, `4008=11`) fails on `400F=0x10`, and the two-check rule adds margin.
* Unknown `4004` values never start anything. Keep a long fallback, e.g. "still initializing after 120 s → show
  the values and offer Start printer". Clearing took 45 s here.
* **Not covered by this capture:** a clean started from the panel, or one after an ink refill, outside power-on.
  Whether `4004` reads 0x0A then too is unknown. The `410F` bit 0 term and `400F` idle cover the pump phase seen
  here. Keep a short idle guard (e.g. 3 s) until a capture of a panel clean shows `4004`.
* **Are the reads safe?** From 0.623 s to 56.200 s the vendor driver sent **zero writes**. It only read `4004`,
  `4008`, `400F`, `40A0`, `40B3` and `410F` (op 0x81), about 3–10 reads/s. The printer's own init ran its full
  45 s under that polling. So reading these six registers during clearing is proven harmless at that rate.
  `0x40C0`, which `needs_startup` reads today, was **not** read during clearing. Previous app power-ons read it
  without trouble, but this capture cannot show that. Prefer gating on `4008/4004/400F/410F` and reading `40C0`
  only for the power-on decision as now. Our probe opening and closing the device every 3 s is also not what the
  vendor does (it holds the device open). The board tolerated it in earlier runs.

## 4. Other ways to start faster without going past observed behavior

| Item | Vendor (this capture) | OpenDTF now | Suggestion |
|---|---|---|---|
| Final cap (tray up 3350) | 1.24–1.34 s, polls `400F` until 0x19 | 2.75 s: 0.2 s settle + fixed `idle(2500)` in `one_pass::cap` | wait for `400F` bit 0 (and verify 0x19 + `4A0C` bit 1, as `maint::tray_up` does) with a 2.5 s timeout: **saves ~1.2 s** |
| First pause of the start-up (`sleep(424)`, `sleep(79)` around the two `R 4004`) | the two `R 4004` 29 ms apart | 0.50 s | the 424 ms is the vendor's poll phase in capture 005, not a board need. Here the two reads were 29 ms apart: **saves ~0.47 s** |
| Authentication pauses (402, 111, 514, 336, 174, 514 ms) | 2.18 s for that segment | 2.05 s | already at or below the vendor. Going shorter would go past observed behavior; leave them |
| Tray down → bank 1 | 1.80 s | ~1.6 s (waits 1.04 + pauses) | no change |
| Banks | 5.06 s | 3.27 s standard / 1.12 s fast | no change |
| Gate | starts 29 ms after `4004=00` | 20 s idle + up to 3 s probe | §3 condition, checks every ~0.5–1 s while waiting |

Also worth adding (correctness, not speed): append block E after the upload as the vendor does (`4004=01`,
`4A0F=20`, `4078..7B`, `400A=52`, `40E0=00`, `40DC..DF`, ...). The functional values are listed in CAPTURE006
phase E and are identical here. That way the white ink loop runs after an OpenDTF start-up. And make the `410B`
pulse read-modify-write (R, R|0x4E, R|0x0E).

## Proven vs likely

* Proven from the pcap and the log timestamps: §1 table, the `400F` segments, the timeline, zero writes before
  56.2 s, write order vs `PROGRAM`, `410B` values, the `4A0F=00` read at power-on, the vendor's cap duration.
* Likely: the meaning of `4004` 0x00 / 0x0A / 0x01 and of `4008` bit 4 (one power-on); `4A0F/4078..7B` = white ink
  loop (log line and write coincide within 4 ms); whether `4004=0A` also appears for a non-power-on clean (unknown).
