# M1630 Pro Board Protocol (working spec)

> Status: **empty.** Filled in during phases 1–3 from captures only. Every fact cites its capture ID. See `../CLEAN_ROOM.md`.

## 1. USB device

| Field | Value | Source |
|---|---|---|
| VID | `0x04B4` (Cypress) | `cyusb3.inf` (public Cypress driver) |
| PID | `0x00F1`, "Cypress FX3 USB StreamerExample Device" (the FX3 SDK example ID, left unchanged by the board vendor) | Windows PnP, 2026-12-18 |
| Speed | High Speed (bcdUSB 2.10 in the descriptor; Colorbox shows "USB2.0") | capture 004; `opendtf probe` on macOS 2026-12-18 |
| macOS access | Works from userspace with no driver: interface 0 is class 0xFF; endpoints 0x01/0x02 OUT, 0x81/0x82 IN (512 B). `opendtf reg-read` returns the expected register values | 2026-12-18 |
| Firmware upload needed? | **No.** It enumerates with app firmware (00F1), not the ROM bootloader (00F3), so the firmware boots from on-board flash. | same |
| Interfaces / endpoints | EP0 control; **0x02 bulk OUT** (register ops); **0x82 bulk IN** (register replies); **0x01 bulk OUT** (raster). Manufacturer string "WLYNBSOFT" | capture 004 |

## 1a. Colorbox output observations

- "Print to file" as performed in capture 000 produced a **mirrored, 24-bit RGB BMP** with the background flattened to white. It has no ink channels and no halftoning, so it is a preview rather than the job stream. The real layer-A job format is still unknown. (capture 000)

## 1b. Layer A: RIP → driver app job stream (TCP 127.0.0.1:9100)

The vendor app `C_M1630 Pro_Driver.exe` starts together with Colorbox. It listens on `0.0.0.0:9100` (jobs) and `0.0.0.0:21005` (a control channel, with Colorbox's main process connected). Jobs are sent by `RIPServer.exe`. One TCP connection carries one job, and nothing is sent back. (capture 001)

**Job = 48-byte header + raster.** All fields are little-endian u32 unless noted:

| Off | Field | Capture 001 |
|---|---|---|
| 0x00 | magic | `0x5555` |
| 0x04 | dpi_x (across carriage) | 720 |
| 0x08 | dpi_y (feed direction) | 1440 |
| 0x0C | row_bytes = ceil(width_px × bpp / 8) rounded up to a multiple of 4 | 1804 |
| 0x10 | rows | 14401 |
| 0x14 | width_px | 7201 |
| 0x18 | width in meters (f32) ≈ width_px / dpi_x × 0.0254 computed in f64. Exact for captures 001/002; capture 003 is 1 ulp lower, probably derived from the UI's mm size. Likely informational. | 0.254035 |
| 0x1C | channels | 5 |
| 0x20 | bits per pixel | 2 |
| 0x24 | passes | 8 |
| 0x28 | 2 in every capture; probably the variable-dot mode (VSD) | 2 |
| 0x2C | reserved | 0 |

**Raster:** `rows × channels × row_bytes`, **row-interleaved** (row r of ch0..ch4, then row r+1). The layout was verified by rendering both candidates, and only interleaved gives a coherent image.
- Channel order: **K C M Y W**, confirmed by the per-patch coverage in capture 003.
- Pixel values: **0 = none, 2 = small (5 pl), 3 = large (7.5 pl)**. Value 1 never occurs (VSD2 mode). CMYK use almost only 2; W mostly 3.
- Bit order within a byte: assumed MSB-first; unverified.
- The image arrives **already mirrored** (confirmed: patch order is reversed in capture 003), and the white underbase is already computed and choked by the RIP.
- The raster is the **full-resolution halftone, not split into passes**. The driver app does the 8-pass weaving and the USB framing (layer B).
- **The job is cropped to the image bounds** (capture 002: 284 × 567 px for a 10 mm square). There is no page-size or offset field, so placement on the film must travel some other way (the :21005 control channel?).
- Capture 002 (fully opaque black square) produced **all-zero data**. Capture 003 prints black fine, so Colorbox most likely auto-removes a uniform background (the corner colour), and on a solid square that is everything. Test images need a transparent margin.
- **An all-zero job hangs the driver** in state `08A0` indefinitely, and later jobs queue behind it (capture 005, 13:19). Restarting Colorbox/driver clears it. Never send an empty job.
- There is no compression. Even a mostly-empty page is sent in full (130 MB for 10×10 in).

### Our encoder vs the vendor

`opendtf make-job` (crate `opendtf-rip::job`) produces jobs with the same geometry and a header identical to the vendor's byte for byte (except the 1-ulp float case above) for the capture-003 strip. The colour separation is different: ours is naive and the vendor's is ICC-based. That's expected until phase 4.

## 1c. Control channel: Colorbox ↔ driver app (TCP 127.0.0.1:21005)

Captured through a logging relay (capture 004). Every frame is **309 bytes**, and several frames may arrive in one TCP read, so split the stream every 309 bytes. Byte 0 is the opcode. Byte 1 is a sub-code or status. Values at bytes 5–8 are often little-endian f32.

| Op | Dir | Meaning (observed) |
|---|---|---|
| `08` | C2S | Status poll, about every 1 s. The reply `08 xx` carries the state: `10`/`00`/`01`/`02` idle, `A0`/`A1` (`A2`/`A3`) printing, `80`/`81` cleaning |
| `0B` | C2S | **Nozzle check** (preceded by a `2C` query). The driver runs it as a small job |
| `0C` | C2S | **Head cleaning** (normal). About 35 s; status `80`/`81` |
| `0D` | C2S | Sent at start-up; reply carries f32 4.0 |
| `23 01` | C2S | Query; reply f32 1.0. Seen when the maintenance panel opened (unconfirmed) |
| `2C` | C2S | Query; reply carries f32 −1.0, or a large float such as `0x477FF179` |
| `36 01` | C2S | Start-up; reply `36 00` |
| `14 19` | S2C | Text (UTF-16LE from byte 9): "printed/total Meter" |
| `14 1A` | S2C | Text: "elapsed/estimate" time |
| `14 1B` | S2C | Text: area/hour and length/hour speeds |
| `14 28` | S2C | f32 mode/progress code (4, 10, 14 = job/nozzle, 21 = cleaning) |
| `14 29`, `14 2A`, `14 2C` | S2C | f32 telemetry during jobs (`2C` rises to 100.0, i.e. percent) |

**Printing needs no control command.** A job arriving on :9100 starts by itself (capture 004, jobs J-a…J-d). A print started from Colorbox (13:00:15) was preceded only by 1-byte `2C` queries. No settings are sent, so the job file is self-contained. OpenDTF replaces both the driver app and Colorbox, so this channel matters only as a map of which operations exist and what they're called.

## 2. Start-up sequence (capture 005, 13:17:31–13:17:43)

The vendor driver brings the board up in ~12 s:
1. **Handshake + homing** (≈100 ops): reads `0x4008`/`0x4004`, writes `0x416C–0x416F`, then an X move with length `0x7FFFFFFF` triggered via `0x400B` (`C4`→`C1`→`C0`) and waits on `0x400F` (`0x19` before, then `0x12`/`0x13` when homed).
2. **Head-board upload** (≈65 k writes, 13 k reads) through the indirect port `0x41C0`–`0x41C2`.
3. **Board tables:** 8,192 writes to `0x5000`+, then 40,960 read-backs (verify). Waits on `0x40D6` = 0.
4. **Idle loop** follows: `0x4108` toggled `0`↔`8` about 14×/s, status reads of `0x4008`, `0x400D`, `0x400F` and `0x417C–0x417F`.

**Vendor control requests (authentication):** about every 0.5 s, including during start-up, the driver sends `0xE2` (OUT, 26 B: `aa 88 08 a3 14 09 00 00 10` + 16 random bytes) and reads `0xE3` (IN, 30 B: `a3 13 10` + 16 bytes + `90 00`, a smart-card style status word). This is a cryptographic challenge/response with a security element on the board. Whether the board *requires* it before printing is being tested by running the start-up without it. OpenDTF will not try to break or forge it.

**First run from macOS (2026-12-18 14:40):** the start-up completed in 11 s with all 5 waits satisfied **without the authentication exchange**. Afterwards `0x400D` = `0x60` and `0x400F` = `0x13`, identical to the state the vendor driver leaves. 217 replies differed during the run, mostly live counters (`0x417C–F`, `0x4A04–7`) and `0x410F` bit 5 (`0x1B` vs `0x3B`).

**Incident 2026-12-18 14:47:** replaying the captured 30-pass strip job from macOS drove the carriage into the home end repeatedly, and the user cut the power. The single-dot job (one pass) had completed. Cause: recorded X/Y move lengths assume the capture session's carriage position (`0x417C` read +4 there and −7 on the Mac), and constant-status polling runs had been replayed as fixed pauses, so moves were issued without confirming the carriage state. **Captured jobs must never be replayed live.** `opendtf init` now refuses anything beyond the start-up window. Next: decode the motion registers and compute moves from the live position, with hard limits.

`opendtf init --capture <your capture>` replays steps 1–3 from **the user's own capture** at run time (the vendor data isn't stored in the repo). Waits collapse into polls that stop on timeout, and the control exchanges are skipped unless `--with-auth`.

## 2b. Motion (decoded from capture 005, test job t11; 2026-12-18)

**Carriage (X) move**
1. Profile: `0x4050–0x4051` table length (`0x0190` for set-up moves, `0x0640` for print passes) and `0x405C–0x405F` divider (speed).
2. Length: `0x4054–0x4057`, u32 **motor steps**.
3. `0x40C0` = `0x38`.
4. Trigger with a three-write sequence on `0x400B`:

| `0x400B` sequence | Meaning |
|---|---|
| `46` → `43` → `42` | move **away from home** (position increases) |
| `44` → `41` → `40` | move **toward home** (position decreases) |
| `C4` → `C1` → `C0`, length `0x7FFFFFFF` | **seek home** (run until the home switch) |

Bit 2 = load, bit 0 = start strobe, bit 1 = direction. Bits 7–6 (`C0` vs `40`) select homing vs print moves (inferred).

**Position:** `0x417C–0x417F`, signed 32-bit, **latched**: toggle `0x4108` bit 3 (write `0x00`, then `0x08`) immediately before reading, as the driver does. Unlatched, the register holds a stale value (it read 5 with the carriage at 411). It reads ~5 at home. The capture ranged from −9 to 10,800, and the widest print job stayed ≤ 6,915. Motor steps ≈ **1.88 × counts**, matching "X gear rate 1.8829" in the vendor clean-settings file. One count is probably 1/720 in (unverified).

**Film feed (Y):** profile `0x4080–0x4081`, length `0x4084–0x4087` (steps), divider `0x408C–0x408F`, `0x40A1` = `0x1A`, trigger `0x40A4` = `04` → `01` → `00`. Per-pass feeds (216, 172, 212 … steps) match the 8-pass weave at ≈ 4.9 steps per 1/1440-in row (vendor "Y gear rate 285.8").

**Film feed details (decoded 2026-12-18, 102 feeds in capture 005):** `0x40A1` is always `0x1A`. The ramp table `0x4080` = steps / 2. The divider `0x408C` = **1,135,810 × √steps** (all feeds match within 0.002 %). `0x40C1` = `0x28` is the feed-motor enable, written once per job. Busy/idle: `0x40A0` reads `0x00` while feeding and `0x09` when idle (≈60–90 ms for a 200-step pass feed). There is no film position sensor (open loop). Only forward feeds were captured; reverse is not decoded. Endless feeds use length `0x7FFFFFFF` with the table capped at 800. **285.8 steps/mm**.

**Rule:** move lengths must be computed from the **live** position read just before each move, clamped to safe limits. Replaying recorded lengths crashed the carriage (§2, incident).

## 3. Status polling and display

- **Idle loop:** about 14×/s `R4108, W4108=00, W4108=08, R417C` (latch + position), plus `R4008, R400D, W4008=11` and status reads `0x400F`, `0x40A0`, `0x40B3`, `0x410F`.
- **Printer display text is written by the host** with vendor control request `0xEC` (OUT), payload `57 4C 1A 20 80 00 <line> 00 10` + 16 ASCII characters (e.g. "    Ready", "Margin:105."), lines 0–3, each followed by `0xED` (IN). Without a host writing it, the printer shows "Offline Mode".
- **Moves:** print-mode X moves need the motor enabled (`0x40C0` = `0x38`; it powers up as `0x3A`). With that, a move ran on 2026-12-18 even while the display showed "Offline Mode".
- **First verified computed move (2026-12-18):** `move-x --by -100` from 411 planned 188 steps and landed at 306 (105 counts). This confirms ≈1.8–1.9 steps/count and the latched position read.

## 4. Command framing (USB, layer B)

**Register ops on EP 0x02, 4 bytes each: `[value] [addr_lo] [addr_hi] [op]`** (capture 004)

| op | Meaning | Reply on EP 0x82 |
|---|---|---|
| `0x80` | write `value` to `addr` | none |
| `0x81` | read `addr` (value byte 0) | the same 4 bytes, with byte 0 = the register value |

- Several ops are packed into one transfer: 8, 12, 16, 20, 36, 48 or 64 bytes, and up to **1024 bytes** (256 ops) for table uploads to `0x5000–0x53FF` at start-up.
- Addresses match the vendor init script's register map (`vendor-data-notes.md` §1). For example, `R 0x4008` returns `0x11` and `R 0x400F` (MAIN_STATUS_3) is polled constantly.
- `WriteOR`/`WriteAnd`/`ReadAnd` in the vendor script are host-side read-modify-write and poll loops built from these two ops.
- Totals across the session: 396k writes, 329k reads. Hottest writes: `0x41C0/0x41C1/0x41C2/0x4108` (head board, about 50k each), probably per-pass control. Hottest reads: `0x400F`, `0x4008`, `0x41C2`, `0x400D`, `0x4108`, `0x417C`, `0x40D6`.

**Raster on EP 0x01:** bulk OUT in URBs of 2,097,152 bytes (2 MiB), plus remainders (70,048 / 1,913,760 / 1,902,240 / 928 / 58,528), plus zero-length transfers.
- The output is deterministic: the same job → the same byte count. The vendor strip printed 3× = 103,775,040 bytes each time (J-a, J-b and the Colorbox print). The nozzle check is 4,953,600 bytes.
- It expands ~38× over the layer-A job (2.7 MB → 104 MB), so the driver weaves and pads the data out to passes / carriage width.
- **Capture 004 truncated every raster URB to 65,508 bytes** (snaplen). Decoding the raster needs a re-capture with a larger snaplen (see the capture plan).

## 5. Commands

| Opcode | Name | Direction | Payload | Response | Source |
|---|---|---|---|---|---|

## 6. Print job sequence
_TBD (captures 007–012)_

## 7. Raster pass format (EP 0x01), working model from capture 005

The driver sends **one buffer per pass**. A buffer can be split across URBs at 2 MiB, and passes with no ink are skipped entirely: a single dot gives exactly one 420,480-byte transfer. Evidence and offsets are in `captures/005-usb-fullpayload-tests.toml`.

| Observation | Model |
|---|---|
| Every buffer size is a multiple of **720** (420,480 = 584 × 720; 668,160 = 928 × 720; 414,720 = 576 × 720) | The buffer is a sequence of **720-byte column blocks**, one per carriage position x |
| A large drop sets a second bit exactly **+352 bytes** after the small-drop bit | Column block = **plane 0 (352 B) + plane 1 (352 B) + 16 B pad**. The 2-bit drop value is split across the two planes |
| A row of dots (t10) gives one byte per dot, all with the same bit `0x04`, at strides of ~720 (alternating 705/735) | **Bit = nozzle** (8 nozzles per byte within a plane). Columns alternate between two nozzle sub-groups (offset ±15 B), consistent with feathering or staggered columns |
| The vertical line (t11) alternates between buffer end (~420 k) and start (~0–350) every pass | **Bidirectional:** forward passes store x reversed (x = 0 at the end), return passes store it forward |
| Buffer columns = inked width + ~568–584 | Margin = the **horizontal span of the six nozzle rows**. Each ink's data starts at its own column offset: C ≈ col 64, Y ≈ 313, M ≈ 334, K ≈ 583, W (two rows) ≈ 562 and ≈ 85 |
| Moving a dot down 1 or 8 rows keeps the same byte and bit, but in a different pass | The row → (pass, nozzle) weave is done by the driver. Feed per pass comes via register ops (to decode) |
| Row 0 (t10) is split over 3 passes | Feathering ("Feather Size" in the UI, default 70 %) |

**Column-block internals (capture 005):** 720 B = **45 groups × 16 B**. Each group = **6 head rows × 2 B** + 4 B padding (bytes 12–15, always 0). The byte pair per head row, i.e. the **physical row order on the head: K (0–1), C (2–3), M (4–5), W (6–7), Y (8–9), W (10–11)**, comes from single dots t01/t06/t07/t08/t09. So each head row has 45 × 16 = 720 bits per column. One small dot = one set bit (t11: 714 bits for 720 dots). In t11, forward passes use odd groups and return passes use even groups.

**Job framing (registers, capture 005):** before the first pass, the driver writes a set-up block that is **identical for every job**: X-motor `0x4050–0x405F`, carriage `0x400B` (c4/c1/c0), `0x40C0=0x38`, `0x401E=02`, head board `0x4120–0x415B`, `0x412C–0x4137`, then `0x410B` = `1E`/`10`, `…`, `DE` to arm. Then the pass buffers stream back to back with **no per-pass register writes**. Afterwards come carriage return moves (`0x4054` lengths), Y-motor `0x4080–0x408F` and the `0x40A4` trigger, and `0x4130`/`0x4134` (the latter = 0x248 = 584 after a 584-column pass, maybe a counter).
- **Pass width is implied by the buffer length.** Registers don't vary with job width.
- **Leading empty rows are cropped:** dots at y = 0, 1 and 8 give identical registers and data. The paper is fed to the first inked row.

### Solved (2026-12-18): full raster model, `tools/raster_model.py`

Reproduces **all 14 captured jobs byte for byte** (capture 005: strip + t01–t13), checked independently. The formulas are in the script's docstring:
- **Bits:** head row r → byte pair 2r/2r+1 per 16-byte group (K, C, M, Wa, Y, Wb). Nozzle q: plane 0 (small) at q, plane 1 at q+180. A large drop sets both. Even columns use even groups, odd columns odd groups. Colour rows use nozzles 90–179, white rows 0–89.
- **Head-row offsets:** horizontal K 0, C 64, M 249, Y 313, Wa 498, Wb 562 columns. Vertical K 0, C +4, M 0, Y +4, Wa −8, Wb −4 rows (1440 dpi).
- **Weave:** pass n starts at row `Y0 − 1404 + 40n + D[n mod 8]`, D = [0,4,7,1,3,5,2,6]. Nozzle q prints row `base + 8q + v[r]`. Even passes are forward, odd reverse. Empty passes are skipped but counted. White runs ~18 passes behind colour.
- **Feathering:** each row is covered by passes n, n+8 and n+16, with nozzle weights `min(q−89, 40, 180−q)/51` (colour). Which pass prints a given pixel comes from a fixed **mask table** (period 544 in x, keyed on y − Y0, per head row). It's deterministic but only known where captures cover it.

**Open:** the vendor mask beyond the captured area (it only matters for byte-exact comparison; **our own driver can use its own feathering mask with the same weights**), the padding constant E, and the pass-count truncation rule.

**Still to pin down:** the exact nozzle → (byte, bit) map inside a 352-byte plane, the per-ink column offsets, the weave (row → pass/nozzle), the pass ordering and direction, and the register ops around each pass (feed length, direction, start position). All the data for this is in capture 005.

## 8. Errors and status bits
_TBD (capture 015)_
