# Capture 010: front-panel keys and the Film Cutting Switch (analysis only)

Source: `$OPENDTF_CAPTURES/010/usb-010-20261219-084612.pcap` (USBPcap, full payload, printer = USB device **13**),
`tap-21005/conn-2-20261219-084814.log` (Colorbox ↔ vendor driver), `NOTES.txt`, `timeline010.txt`.
Nothing here came from a vendor binary, and nothing here talked to USB. Every claim marked *proven* is checked by
`verify010.py` (`OPENDTF_CAPTURES=… PYTHONDONTWRITEBYTECODE=1 python3 verify010.py` → **ALL PASS**, 55 checks, < 1 s).
Times are the PC clock (UTC−6). Notation: `W a=v` write, `R a` read, K = 1.8829 X steps per count, "count" = latched `0x417C`.

| Fact | Value |
|---|---|
| Register traffic | 08:47:49.110 – 08:50:35.246. Two driver start-ups (08:47:49, 08:48:08; Colorbox was restarted) |
| Panel session | 3C frame → HELLO → 00 frame at 08:47:58 and 08:48:21, then lines and a 00 frame every ~3.05 s (same as `display.rs`) |
| Print jobs | none (no 9100 connection, no EP 0x01 data) |
| Who reacts to keys | the **vendor driver** (the USB host process). It polls the key register, draws the menu, and moves the motors. Colorbox gets only the driver's state code (`14 28`). It never sees a key and never sends a move (proven 3.1–3.3) |

## 0. Corrections to the Windows reading

1. **0x400D does not step through values.** Every press goes 0x60 → code → 0x60 within 0.17–0.38 s (2–4 polls). The
   "60 → 7e → 71 → 75 → 76 → 79 → 72" sequence lists only the first appearance of each value. There are **24 presses**
   (proven 1.3).
2. **`14 28` is not a key event.** It is the driver's operation state, the same number as the panel title it draws
   at that moment: 4 Ready, 8 Move X, 9 Move Y, 10 Move Tray, 28 Cutting (46/46 frames within 0.25 s, proven 3.1;
   CAPTURE006 already had 2 start-up, 20 load ink, 21 cleaning). ENTER, and RETURN inside the menu, produce no
   `14 28` frame at all (proven 3.3).
3. The "candidate RETURN ×3" (8.0 at 08:48:40–42) is right. The "ENTER twice ×3" (9.0 ×6) is wrong: those are the
   DOWN and UP film feeds. The arrows' 8.0 run is LEFT and RIGHT. 10.0 at 08:49:21.311 is the automatic cap after the
   carriage got home.
4. **0xEC wIndex 8 is the HELLO frame** we already send (`59 4C 57 01 08 E9 00 EE`). It is not a key command (§2.3).
5. **The cut had no film feed.** The cut writes 401E and the carriage traverses, but there is no forward or reverse feed (§4).
6. Older docs: the start-up `W 4008=15, W 4008=11` (CAPTURE006 §1.1, phase A) is **the key acknowledge** (§2).
   PASS_SPEC §11 says the 2026-12-18 safety stop latched `400D=0x75`. **0x75 is the DOWN key's code** (§1). That reading was
   probably a DOWN press that was never acknowledged, not part of the stop. `400F=0x37` is the real stop flag (inferred).

## Timeline

| Time | 400D / input | What the host did | Panel / `14 28` |
|---|---|---|---|
| 08:47:49–08:48:25 | | two start-ups (each with `4008=15/11` once), uncap + cap | Ready / Move Tray |
| 08:48:40.245, 41.547, 42.543 | 7E ×3 | ack only; carriage at count 1, nothing moves | "Move X" ~0.27 s each, 8.0 |
| 08:48:45.394 | 71 | ack only | main menu |
| 08:48:47.837 | 71 | ack only | submenu |
| 08:49:00.869, 01.523 | 7E ×2 | ack only | back to main menu, back to Ready |
| 08:49:04.417 – 06.516 | 75 ×4 | 3 forward feeds, run while the key is held (the 3rd press was dropped) | Move Y, 9.0 |
| 08:49:07.653 – 09.214 | 76 ×3 | 3 reverse feeds, run while the key is held | Move Y, 9.0 |
| 08:49:10.453 | 79 | uncap only (tray down to the sensor), then a stop pattern, no X move | Move X, 8.0 |
| 08:49:13.086, 13.760, (14.434) | 79 ×3 | 2 open-ended AWAY moves, each stopped after the key was released | Move X; then "Home" soft label |
| 08:49:15.440 – 20.475 | 72 ×6 | 5 open-ended HOME-ward moves (one press dropped). The last one reaches home (231 steps) | Move X |
| 08:49:21.283–21.418 | | idle motor restored; **cap** (tray up 3350) | Move Tray 10.0 |
| 08:49:40.807–41.821 | 40B3 = 0x13 | (switch held) | |
| 08:49:41.377 | 4A0D = 0x20 | **manual cut** starts 24 ms later (§4) | Cutting 0 → 33 → 67 → 100 %, 28.0 |
| 08:49:54.43–54.55 | | flash read/program (vendor bookkeeping, never replicate) | |
| 08:49:55.450 | | cap (tray up 3350) | Move Tray 10.0, then Ready |

---------------------------------------------------------------------------------------------------

## 1. The key register 0x400D (Q1)

**Proven** (1.1–1.5): idle = **0x60**. A key reads **0x70 | code** (bit 4 = key pending/pressed, low nibble = key).
It is polled every ~84 ms (median) inside the idle loop.

| 400D | code | Key (user's order) | Presses | What the driver did |
|---|---|---|---|---|
| 0x7E | E | **RETURN** | 3 at Ready, 2 in the menu | Ready: "Move X" with no motion (carriage already home; inferred = "carriage home"). Menu: back one level |
| 0x71 | 1 | **ENTER** | 2 | open the menu; open the highlighted item |
| 0x75 | 5 | **DOWN** | 4 | film feed **forward** (`40A1=1A`) while held |
| 0x76 | 6 | **UP** | 3 | film feed **reverse** (`40A1=18`) while held |
| 0x79 | 9 | **LEFT** | 4 | carriage **away** from home (+counts) while held; the first press from capped only uncaps |
| 0x72 | 2 | **RIGHT** | 6 | carriage **toward home** while held. Arriving at home → automatic cap |
| (none) | – | **Film Cutting Switch** | 1 | not on 400D (stays 0x60, proven 8.1): `40B3` bit 4 and `4A0D` bit 5 (§4) |

* It is **a code plus a pending/pressed bit**, not a bitmask (one key at a time, never two code bits OR'ed in this
  capture) and not a counter (the same key repeats the same value). Seen low nibbles: 1, 2, 5, 6, 9, E. They fit a
  2 × 4 matrix (bits 0–1 = row 01/10, bits 2–3 = column 0–3), which is a guess with no consequence.
* The key names come from the user's order: RETURN first, ENTER twice, then DOWN, UP, LEFT, RIGHT. The capture order
  is 7E×3, 71×2, 7E×2, 75×4, 76×3, 79×4, 72×6. The two extra 7E presses closed the menu (the user did not mention
  them), and each arrow was pressed 3–6 times. The functions are proven (menu behavior, feed direction, move direction).
  The *names* are inferred from the user's order. Whether "away from home" is physically leftward cannot be seen on USB
  (inferred from the order; home would then be at the right end).
* The board does not queue presses. The driver acts on the press edge and drops a press that lands while the previous
  action is still running or settling: DOWN #3, LEFT #4 and RIGHT #2 (proven 5.3, 6.9; that the cause is "busy" is
  inferred).

## 2. Acknowledge (Q2)

### 2.1 The mechanism (proven 2.1–2.4)
The idle loop polls every ~80 ms with `R 4008, R 400D, W 4008`:

```
R 4008 (=0x11)
R 400D
if 400D == 0x60:  W 4008 = 0x11                      1471/1471 cycles
else:             W 4008 = 0x15 ; W 4008 = 0x11      70/70 cycles (two separate transfers, < 1 ms apart)
```

**`0x4008` bit 2 (0x04) is the key acknowledge.** The only other `4008=0x15` writes are the two start-up handshakes
(`R 4004, R 4008, W 15, W 11`, CAPTURE006 phase A). They clear any key latched while no host was polling. The host
**never writes 0x400D** (proven 2.5), and nothing else changes in the cycle: during the RETURN/ENTER presses the only
registers written are `4008` and the `4108` latch (proven 2.6).

Under Colorbox each press reads non-idle for 2–4 consecutive acknowledged polls and then 0x60. With OpenDTF on the Mac
(heartbeat `4008=0x11` only), the first press latched 0x7E and nothing changed after that. Together these give the
**inferred** model: *the board latches one key in 400D until the host pulses 4008 bit 2. While the key is still held
it is reported again.* The capture cannot tell whether 400D follows the key while it is held (level) or is cleared by
each acknowledge and set again (latch plus re-trigger), because the vendor acknowledges every poll. Both models lead
to the same host loop. The Mac test in §6 separates them.

### 2.2 No enabling step (proven 2.10, 2.11; inferred conclusion)
Key reporting needs nothing beyond what OpenDTF already sends. Colorbox's panel opening is the same as ours (3C session
frame, HELLO, 00 session frame, line frames, the 0xED read after each). The first press (08:48:40.245) was reported and
acknowledged before any mid-session HELLO, and the Mac test also saw the first press reported. The only missing piece
is the acknowledge.

### 2.3 0xEC wIndex 8 (proven 2.7–2.9)
It is the 8-byte HELLO `59 4C 57 01 08 E9 00 EE` (= `display::HELLO`), sent 4 times: at both session openings
(08:47:58.399, 08:48:22.113) and mid-session at 08:49:09.025 and 08:50:10.468. Each time the 0xED read returns
`10 59 4C A8 01 10 E9 00 C0 49 01 61 02 00 00 00 B4`, the same reply every time.
* The 08:49:09.025 HELLO came 0.61 s after the only session-frame reply whose byte 7 was not 0xFF (`…06…` at
  08:49:08.416, during an UP press). The 08:50:10 one has no visible trigger. Not needed for keys. The meaning of byte 7
  is open: two other session frames sent while a key was held still returned 0xFF.

## 3. Who moves what (Q3)

**The board's firmware acts on no key.** Every 400F idle→busy transition (19) follows a host `400B` trigger, the film
motor starts only after a host `40A4=01`, and the carriage count changes only after host X triggers (proven 7.1–7.3).
RETURN at Ready changed nothing on the bus except the acknowledge (proven 7.4).

### 3.1 UP / DOWN: film feed while held (proven 5.1–5.7)
```
start (≤ 0.12 s after the press is seen):
  R 40A4 (=00), R 40A1 ; W 40A4=04, 40A1=1A (DOWN) | 18 (UP), 4080..81=800, 4084..87=0x7FFFFFFF, 408C..8F=45 432 303 ;
  W 40A4=01 ; W 40A4=00                                     -> runs until stopped (long-feed profile of CAPTURE009 §3.2)
stop (0.015–0.10 s after the first 0x60 poll), done twice, 0.001–0.13 s apart:
  R 40A4 (=00) ; W 40A4=04 ; R 40A2 (=03) ; R 40A4 (=04) ; W 40A4=00
```
* **`0x4A04..07` (u32) = film position in motor steps, and `14 2A` (f32) = `4A04` / 286.65 mm** for every value
  (proven 5.6). The three forward taps added +1846, +1805 and +1839 steps (≈ 6.4 mm each). The three reverse taps
  total −6455 steps (−22.5 mm). Net for the session: −3.37 mm.
* `40A1` is left at 0x18 after the UP feeds, the same persistence as CAPTURE009 §3.2.
* The stop sequence (`40A4` 04 → 00 with no 01) is **new** (inferred: "stop film motor").

### 3.2 LEFT / RIGHT: open-ended carriage moves stopped on release (proven 6.1–6.9)
```
LEFT from capped: R 4A0C (=02), 4A0E, 40C0 (=3A) ; tray down to the sensor (len 0x7FFFFFFF) ; idle motor stop ;
                  no X move (the key was already released), then the stop pattern
AWAY : 400B=40/42 (R), 4AE0=00, tab 850, div 28 075 867 (fast park profile), len = floor(K × (13 890 − count)) ; 46/43/42
HOME : same profile, len = floor(K × count) ; 44/41/40
stop : W 400B = R, R|4, R, R|4 (bit 0 never set), then W 400B = R  (~0.13 s later, or at once)    <- new pattern
```
* AWAY moves aim for a fixed far end of **13 890 counts** (490 mm), and HOME-ward moves aim for home. The driver
  stops the move after the key is released. 5 of 6 stops came 0.33 s after the start. One came at 1.02 s, because a
  second LEFT press 0.67 s later kept the move going (proven 6.6, 6.7).
* Each tap moved ≈ 4 400 steps ≈ 2 350 counts ≈ 83 mm. From capped, the first LEFT press only uncapped.
* `0x4058..5B` reads back the steps the last move made (3350 after the cap, 3351 for the tray down, 4429 / 13 511
  / 4439 / … for the X taps; inferred: within 0.4 % of K × Δcount).
* The last RIGHT tap (231 steps from count 123) reached home with no stop, and the driver then restored the idle motor
  and **capped automatically** (tray 3350, "Move Tray") (proven 6.8). While the carriage was away, the ready screen's line 3 showed
  **"Home"** (left) instead of "Menu" (right) (proven 4.2). That suggests RETURN = "carriage home and cap" at Ready (inferred;
  RETURN was only pressed at home, where it did nothing).
* **Not to be copied.** These are open-ended moves (0x7FFFFFFF feed, 13 890-count target) that depend on a stop
  command OpenDTF has never validated. They also exceed our measured travel (13 816). See §5.

## 4. The Film Cutting Switch (Q4)

**Input** (proven 8.1–8.4): not 0x400D. `0x40B3` went 0x03 → **0x13** (bit 4) on three polls (08:49:40.807–41.821,
polled every ~0.5 s) and `0x4A0D` read **0x20** (bit 5) once, at 08:49:41.377. `4A0D` is polled at 1 Hz and is not
read again until 08:49:54.218 (0x00). **The trigger is 4A0D bit 5.** Two 40B3=0x13 reads came earlier and started
nothing, and the cut began 24 ms after the 4A0D read. That 4A0D is the trigger is inferred; the timing is proven. The
host never writes 4A0D or 40B3, so there is no visible acknowledge. Whether 4A0D bit 5 clears on read, on release, or
by itself is **open**. 40B3 bit 4 is most likely the raw switch level (inferred).

**Sequence** (proven 8.5–8.12):
```
08:49:41.377  R 4A0D = 20                                        -> 14 28 = 28.0, "Cutting... 0.00%"
08:49:41.556  R 4A0C (=02), 4A0E, 40C0 (=3A) ; tray DOWN to sensor (len 0x7FFFFFFF)    ; uncap ("33.33%")
08:49:42.200  idle motor stop (4A0F=00, 4078..7B=0)
08:49:43.126  R 4A0C (=00), 4A0E (=00), 40C0 (=38) x2
08:49:43.248  X AWAY 26, tab 850, div 77 743 178                 (count 1 -> 15)
08:49:43.369  R 401F ; W 401E=10, 401F=00                         ; CUTTER ON
08:49:43.482  X AWAY 22 417, same profile
08:49:48.517  R 401E (=10), R 401F ; W 401E=00, 401F=00           ; CUTTER OFF after 5.149 s, count 11 937
08:49:48.642  X HOME 22 476 = floor(K × 11 937), same profile     (-> count -18)
08:49:53.913  X AWAY 33 = floor(K × 18), tab 50, div 1 817 292 157 ; correction ("66.67%")
08:49:54.302  idle motor restore ("100.00%")
08:49:54.43   flash read x8 / program x2 (40D0=1D) - vendor bookkeeping, never replicate
08:49:55.450  cap: tray up 3350 ("Move Tray"), Ready at 08:49:56.8
```

**Diff against the automatic cut (CAPTURE009 §3.1):**

| Step | 009 automatic (after a job) | 010 manual (switch) |
|---|---|---|
| Start state | uncapped, parked after the job | **capped** at home: uncaps first (tray down 0x7FFFFFFF) |
| Forward feed +100 mm (28 665) | yes | **none** |
| X AWAY 26 → cutter on → AWAY 22 417 (tab 850 / div 77 743 178) | yes | **identical** |
| Cutter on → traverse start | 0.112 s | 0.113 s |
| Cutter on-time | 5.165 s | 5.149 s |
| End count | 11 951 (11 938 before return) | 11 937 |
| Return | HOME floor(K×count), AWAY correction 30 (count −16) | HOME floor(K×count), correction 33 (count −18) |
| Reverse feed −60 mm (17 199) | yes | **none** |
| End | job end, flash, cap | flash, cap |

The traverse, the cutter timing and the return are the same. The manual cut has **no feeds at all**: the user positions
the film, and the switch only cuts it.

## 5. Panel menu (Q5)

All drawn by the vendor driver as ordinary 0xEC line frames (proven 4.1). Cursor = `|` in column 1. Labels are cut to
16 characters, and nothing scrolls.

```
Ready screen          line 0 "Ready", line 1 print margin (mm), line 3 soft labels:
                      right "Menu" (ENTER) when the carriage is home; left "Home" (RETURN) when it is away
 ENTER -> main menu   > Head calibration      (ENTER opens)
                        Head clean            (not opened here)
                        System settings       (not opened here)
   ENTER on "Head calibration" ->  > Head check (nozzle-check print, inferred)
                                     Vertical calibration (alignment print, inferred)
   RETURN -> one level up; RETURN at the main menu -> Ready
Status screens        "Move X", "Move Y", "Move Tray", "Cutting..." + percentage (0 / 33.33 / 66.67 / 100 %)
```
Not exercised: UP/DOWN inside the menu, opening Head clean or System settings, running an item.

---------------------------------------------------------------------------------------------------

## 6. Implementation guidance for OpenDTF (implemented: see §9)

### 6.1 Key polling loop
* Fold it into the existing idle heartbeat (≈ 80 ms): `R 4008`, `R 400D`; then
  `400D == 0x60` → `W 4008=0x11`; otherwise `W 4008=0x15`, `W 4008=0x11`. Keep doing this during jobs and maintenance
  (the vendor's loop never stops; keys are simply ignored while busy).
* Decode: `v & 0xF0 == 0x70` → key `v & 0x0F`: E RETURN, 1 ENTER, 5 DOWN, 6 UP, 9 LEFT, 2 RIGHT. Any other value: log it
  and do not act (unknown key or a fault code).
* Events: **press** = first non-idle poll after 0x60 (or a change of code), **release** = first 0x60. Held = the same
  code on consecutive polls. Act on the press edge only. Drop presses while an action runs (the vendor does), or queue at
  most one.
* Film Cutting Switch: poll `4A0D` (the vendor polls at 1 Hz; use ≤ 250 ms) and `40B3`. Trigger on the **rising edge of
  4A0D bit 5**. Log 40B3 bit 4 alongside it until the Mac test settles which one to use.
* **Pre-check fix:** `cutter.rs` (`st[2] != 0x60`) and `maint.rs` (`400D != 0x60`) refuse to run after any key press
  that was not acknowledged. That is the state the Mac test produced. Before those checks, run one acknowledge cycle,
  then re-read. Accept 0x60, or wait up to 1 s for a held key to be released. Do not treat 0x7x as a fault.

### 6.2 Key → action map (our app; bounded moves, never the vendor's open-ended ones)
Motion rule (memory: motion safety): every move is computed from the live position and the hard limits. No
0x7FFFFFFF feeds, no "run to 13 890 and stop on release".

| Key | Ready screen | Our panel menu | While busy |
|---|---|---|---|
| LEFT | `Printer::jog(+142)` (5 mm away). While held, repeat after each jog completes. `jog()` already lowers the tray first and clamps to `max_travel` | previous field / decrement | ignore |
| RIGHT | `Printer::jog(-142)`, clamped at home. If it ends at \|count\| ≤ 15, run `home_and_cap` (the vendor caps automatically) | next field / increment | ignore |
| DOWN | `feed_film(5.0)` forward per press, repeat while held | cursor down | ignore |
| UP | reverse 5 mm per press (`feed_media(…, Reverse)`), with a session reverse budget ≤ `MEDIA_RETRACT_MAX_STEPS` (60 mm) since the last forward feed | cursor up | ignore |
| ENTER | open our menu (line 3 label "Menu", right) | select | ignore |
| RETURN | carriage away: `home_and_cap` (line 3 label "Home", left). At home: nothing | back; at top → Ready | **cancel** the running job/operation via `JobControl` (ours; the vendor's behavior was not captured) |

Show the soft labels the way the vendor does: "Menu" right-aligned on line 3, "Home" left-aligned when the carriage is
away. Show "Move X" / "Move Y" while moving.

### 6.3 Film Cutting Switch → cut
* Only when the "Manual cutter" setting is on, the printer is idle, and no job is running. Otherwise log
  "cut switch ignored (manual cutter off / busy)".
* Run `Printer::cut` **without its two film feeds**. The vendor's manual cut is uncap → X 26 → cutter on → 22 417 →
  off → home + correction → cap, with no +100 mm and no −60 mm. The current `cut()` always feeds (+40 mm net per press).
  Add a `CutKind::Manual` (or `feed: bool`) that skips steps 2 and 8. Everything else in `cut()` (from-home check, tray at
  sensor, cutter-off on every path, `cut_limit`) applies as is. `cut()` already lowers the tray, so starting capped is
  fine.
* Debounce: ignore further switch edges until the cut has finished and capped, plus 2 s.

## 7. Live test on the Mac that settles the acknowledge (proposed; not run)

**Step A: strictly read-only** (the board moves nothing by itself, proven §3). Use `watch-keys` at 20–50 ms with
`400D 4008 4A0D 40B3`, heartbeat `4008=0x11` only, as before:
1. Press and **hold** RETURN for 3 s, release, then press LEFT. Expected: 0x7E from the first poll, still 0x7E after
   release and after LEFT (latched, first key wins).
2. Press the Film Cutting Switch briefly, then hold it for 3 s. Watch whether `40B3` bit 4 follows the switch level and
   whether `4A0D` bit 5 stays set after release (latched), clears on the next read (clear-on-read), or follows the level.
   This settles the open question in §4 with zero writes.

**Step B: one non-motion register write** (this is the acknowledge itself, so it cannot be fully read-only). It is the
same pair the start-up and the vendor write; it touches no motor, pump or cutter register. With 400D stuck at 0x7E from
step A and no key held:
1. Write `4008=0x15` then `4008=0x11` once, and read 400D every 20 ms. **Expected: 0x60 on the next read.** That proves
   the acknowledge.
2. Hold LEFT and repeat the pair every 80 ms. If 400D stays 0x79 while the key is held and returns to 0x60 on release,
   the board reports the key level once acknowledged. If it alternates 0x79 / 0x60, each acknowledge clears the latch and
   the held key sets it again.
3. Optional: write only `4008=0x15` (no 0x11) to see if the pair is required.

This needs a `watch-keys --ack` option (implemented: §9).

## 8. Proven vs inferred vs open

| Claim | Status |
|---|---|
| 400D idle 0x60, keys 0x70\|code; 24 presses, order and timing | proven |
| Code → function (menu, feed fwd/rev, X away/home) | proven; key *names* inferred from the user's order |
| Ack = `4008=0x15` then `0x11` in the poll cycle iff 400D ≠ 0x60 (70/70, 1471/1471); start-up does it too | proven |
| Ack is what clears the latch | inferred (Mac latch + this capture); §7 step B proves it |
| No enabling step; HELLO (wIndex 8) unrelated to keys | proven (first press before the mid-session HELLO) |
| `14 28` = driver state = panel title | proven 46/46 |
| Firmware moves nothing by itself | proven (19 motor starts, all host-triggered) |
| Feeds: 0x7FFFFFFF run, stop `40A4 04→00` after release; 4A04 = film steps, `14 2A` = mm | proven |
| X: open-ended, far end 13 890, stop pattern on 400B after release; auto-cap at home | proven (sequence); that the 400B pattern means "stop" is inferred |
| Cut switch = 4A0D bit 5 (trigger) and 40B3 bit 4 | values proven; **both follow the switch level** (live read-only test 2026-12-19, §9.1) |
| Manual cut = auto cut without both feeds, from capped | proven (1 sample) |
| PASS_SPEC 400D=0x75 "safety stop" = an unacknowledged DOWN | inferred |
| Session-reply byte 7 = 0x06 once; the 08:50:10 HELLO trigger; `14 28` byte 11 (02/00) | open |
| In-menu arrows, other menu items, keys during a print job | not captured |

## Scripts (run with `OPENDTF_CAPTURES=<captures dir> PYTHONDONTWRITEBYTECODE=1 python3 …`)

| File | Purpose |
|---|---|
| `cap010.py` | Parser: register ops, control transfers with data stages, 21005 tap frames, `14 28` events, panel lines. Cache in `$OPENDTF_CACHE` or `$TMPDIR` |
| `keys.py` | Press table (code, polls, events), X/tray starts with position, stop patterns, feed starts/stops |
| `dump.py` | `dump.py 08:49:40 08:49:58 [--all]`: one window with the idle loop folded away, panel frames as text |
| `verify010.py` | Re-checks every proven claim (55 checks) → ALL PASS |

## 9. Implemented (2026-12-19, branch `feat/panel-keys`)

### 9.1 Live read-only results (Mac, main's `watch-keys`, ≈ 100 ms polls, heartbeat 0x11 only, no ack)

* **Hold RETURN 3 s, release, then LEFT:** 400D went 60 → 7E at the press and **stayed 7E**; LEFT was never
  reported. Without an acknowledge the board latches the first key (confirms §2.1).
* **Film Cutting Switch, tap then a 3 s hold:** the tap was **not seen** (a ≈ 100 ms poll is too slow). The hold
  showed `4A0D` 00 → 20 and `40B3` 03 → 13 at the press, both back to 00 / 03 at the release ≈ 3 s later. So
  **4A0D bit 5 and 40B3 bit 4 follow the switch level**: not latched, not clear-on-read (settles the open point of
  §4). The vendor's 1 Hz poll worked only because the user held the switch.
* Consequences, all built in: the app reads the switch every 40 ms; a press must read set on 2 consecutive polls
  (debounce); it fires once and never again until a release (0) is seen; the UI and docs say **hold** the switch.
* Not yet run: §7 step B (the acknowledge itself), now possible with `opendtf watch-keys --ack`.

### 9.2 What was built

| Piece | Where |
|---|---|
| Key decode (`0x70\|code`), `poll_key` (acknowledge `4008=15`, `4008=11` only for `0x7x`; any other value is left alone), `drain_keys` (ack until idle, wait ≤ 1 s for a held key) | `crates/opendtf-usb/src/keys.rs` |
| `CutSwitch`: level input, seen-clear → set on 2 polls → fire once; re-arms on release; never while busy; 2 s hold-off after any busy period | `keys.rs` |
| Cutter and maintenance pre-checks acknowledge a pending key first, then check 400D (§6.1 fix). A held key (> 1 s) or a non-key value still refuses | `cutter.rs` `cutter_ready`, `maint.rs` `precheck` |
| `Printer::cut_manual` = `cut_with(CutKind::Manual)`: the CAPTURE009 traverse with every rule, **no +100 / −60 mm feeds** | `cutter.rs` |
| Panel cancel during a job: RETURN → "Cancel print? ENTER = yes, RETURN = no" (panel and app dialog), ENTER → `JobControl::cancel` (the existing safe stop). Keys read once per pass boundary and in the pause loop; the acknowledge is written only when a key is pending | `control.rs` `panel_key`, `one_pass.rs` `job_keys` |
| Simulator: 400D latch, held keys re-reported after each ack, `4008` bit-2 acknowledge, cut switch level on 4A0D bit 5 / 40B3 bit 4 | `maint/sim.rs` |
| `opendtf watch-keys [--ack] [--every-ms 30]`: polls 400D 4008 4A0D 40B3, names each key, reports the cut switch bits; no register writes without `--ack` | `opendtf-cli` |
| App: the printer service holds the device while idle and Ready (keep-alive on) and runs `PanelKeys` every 40 ms (switch every tick, keys every 80 ms, panel every 1.5 s). Key map and menu as §6.2, with bounded moves only: LEFT/RIGHT = `jog(±step)` clamped to the profile travel (RIGHT only when away), DOWN = `feed_film(step)`, UP = `feed_media(step, Reverse)` from home, ≤ 60 mm in a row since the last forward feed, RETURN = Home & cap when away, ENTER = menu (Nozzle check, Head clean, Cut film, Home & cap, Back; each asks first). A held arrow repeats every ≥ 250 ms only when 400D reports it again right after an acknowledge. Keys latched while anything else ran are dropped. Ready screen: "Menu" right, "Home" left when away | `opendtf-app/src/panel.rs`, `device.rs`, `print.rs` (`run_manual`, `open_printer`), `main.rs` (`panel_action`) |
| Preferences → Printer → "Manual cutter (Film Cutting Switch)", off by default; off = the panel shows "Manual cutter / is off" | `prefs.rs`, `view_prefs.rs` |

Not copied from the vendor: the open-ended hold-to-move (13 890-count target, 0x7FFFFFFF feeds, stop on release).
Every move is a single bounded, checked move from the latched position.

Unconfirmed on the printer: the acknowledge (§7 step B), the acknowledge written during a print job (no capture
has keys during a job), the manual cut on our code, and whether a held key reads as a level or re-triggers
(both are handled: a repeat needs two reads in a row).

## 10. Acknowledge proven live (2026-12-19, Mac, `opendtf watch-keys --ack --every-ms 30`)

- Each of the six keys was pressed once: RETURN 0x7E, ENTER 0x71, UP 0x76, DOWN 0x75, LEFT 0x79, RIGHT 0x72. **Every key was reported**, so writing `4008=15, 4008=11` clears the latch and the next key is seen (before, without the ack, only the first key ever appeared).
- **While a key is held, the board reports its code again on the poll right after each ack**, and 400D returns to 0x60 on release. LEFT held for about 2 s reported 0x79 continuously after every ack. So 400D gives the key LEVEL once acknowledged: hold-to-repeat needs no timing guess, only "still pressed after the ack".
