# Capture 017: one idle hour with Colorbox connected (white stir and loop timers)

Source: `captures/017/idle.pcap` (USBPcap, full payload, printer = USB address **32**, 04B4:00F1) and `NOTES.txt`.
This is analysis only: nothing here talked to USB, and nothing came from a vendor binary. **Times are PC clock.** The
pcap timestamps are the PC's own clock (UTC-6), so they need no offset. The first packet is 15:01:05.545, and the
driver log line "USB Open success 15:02:15.232" falls next to the first post-reopen op at 15:02:15.254. Notation:
`R a=v` is a read reply, `Q a` a read request and `W a=v` a write.

Reproduce: `tools/capture011/cap011.py` parses this pcap unchanged. Call `configure('017', 32)`, then set `PCAP` to
`idle.pcap`. The scratch parser that was used gives the same result: 899 103 ops on device 32, of which
212 066 are W. Device 3 on the same bus is a Bluetooth HCI dongle and was ignored.

Timeline in the pcap: the old Colorbox session polls from 15:01:05 to 15:01:21. There is no traffic from 15:01:21 to
15:02:15 (Colorbox closed). The new session opens at 15:02:15.254. Its start-up and Ready parameter push run until
15:02:27.811, which is the **last non-poll write in the capture**. Steady idle polling then runs until
16:03:08.853.

## 1. Writes at Ready: stir set and loop set

Measured, in wire order. Every op in each group went out within about 1 ms.

| Time | Op | Value | Meaning (from DeviceDrive.xml mapping) |
|---|---|---|---|
| 15:02:25.521 | `Q 4A0F` / `R 4A0F=0x20` | | read-modify-write of the enable |
| 15:02:25.521 | `W 4A0F=0x20` | 0x20 | enable bit 5, unchanged (it already read 0x20) |
| 15:02:25.521 | `W 40C3=0x1E` | 30 | stir interval I1[7:0] |
| 15:02:25.521 | `W 40C6=0x00` | 0 | stir interval I1[15:8] |
| 15:02:25.521 | `W 40C4=0x3C` | 60 | stir work W1[7:0] |
| 15:02:25.521 | `W 40C5=0x00` | 0 | stir work W1[15:8] |
| 15:02:25.522 | `Q 4A0F` / `R 4A0F=0x20` | | |
| 15:02:25.522 | `W 4A0F=0x20` | 0x20 | |
| 15:02:25.522 | `W 4078=0x9E` | 158 | loop interval I[7:0] |
| 15:02:25.522 | `W 407B=0x05` | 5 | loop interval I[15:8], so I = 0x059E = **1438** |
| 15:02:25.522 | `W 4079=0x3C` | 60 | loop work W[7:0] |
| 15:02:25.522 | `W 407A=0x00` | 0 | loop work W[15:8] |
| **15:02:26.482** | `Q 4A0F` / `R 4A0F=0x20` / `W 4A0F=0x20` | | loop set written **a second time** |
| 15:02:26.482 | `W 4078=9E, 407B=05, 4079=3C, 407A=00` | | same values and order as above |

* **The stir set is written at Ready (confirmed).** It is written once, at 15:02:25.521. That is in the Ready
  parameter push, 0.31 s before the log line "PWCParam_Ready enable_spit" (15:02:25.828) and 0.59 s before
  "UpdateMachStatu2Ready" (15:02:26.112). Just before it come `W 4160/4161=FF` and `W 412C..412F`. Just after it
  come `4009`, `40C1`, `W 4004=01`, `400A`, `40E0` and `40DC..40DF`.
* The order within each set is fixed: low interval, high interval, low work, high work (`C3,C6,C4,C5` and
  `78,7B,79,7A`). Each set comes right after a read-modify-write of `4A0F` (0x20 read and 0x20 written back).
* The loop set is written twice. The second write, at 15:02:26.482, comes 12 ms after the log line
  "CHeadProtect_S1: open whitinkloop" (15:02:26.4696), so that log line is the second write. The stir set is **not**
  written again then.
* Neither set is written again later in the capture, and no host op reads these registers back. The only other
  access to this area is `Q 4A0E` → `0x00` at 15:02:20.163.

Also at 15:02:26.48 (measured, meaning inferred): straight after the second loop write, Colorbox reads the
`0x5000–0x5FFF` window through 1024-byte replies, 40 960 reads from 15:02:26.354 to 15:02:26.676, with pages selected
through `40D0..40D6`. It then writes a 4 KB record there. The record holds `5000=0x15` (21), `5001=0x0C` (12),
`5002..03=0x07EA` (2026), `5004=0x02`, `5005=0x0F`, `5008=0x0F` and `500A..0B=0x0386` (902), plus check bytes at
`5FFA..`. The record it replaced, as read back, held `5004=03`, `5005=0E` and `500A..0B=0x034B` (843). 902 is 15×60+2
and 843 is 14×60+3. So this is *likely* a timestamp record with a date and the time as minutes of day, written
once at Ready. It is not a periodic timer and was not touched in the idle hour.

## 2. What Colorbox polls in idle, and what changes during the stir runs

Measured, 15:03:00–16:03:00. All of these are reads unless noted.

| Register(s) | Rate (median gap) | Reply value, whole hour | Notes |
|---|---|---|---|
| `4008` | ~0.084 s (~12/s) | **0x11** always | each read pairs with `400D` and is followed by `W 4008=0x11` (echo of the read value) |
| `400D` | ~0.093 s | **0x60** always | |
| `4108` | in bursts, ~13.5/s average | **0x08** always | each read is followed by `W 4108=0x00`, `W 4108=0x08`, then a 4-byte read of `417C..417F` |
| `417C..417F` | with `4108` | **00 00 00 00** always | |
| `400F` | ~0.2 s | **0x19** always (since 15:02:29.136) | |
| `410F` | ~0.37 s | **0x0B** always | |
| `40A0` / `40B3` | ~0.76 s | **0x09** / **0x03** always | |
| `4A04..4A07` (4-byte read) | 1.007 s | **00 00 00 00** always | |
| `401E` | 1.007 s | **0x00** always | |
| `4A0D` | 1.013 s | **0x00** always | |

**No polled register changed value at any time in the idle hour.** Every reply after 15:02:29.136 is identical to
the table above: 190 413 four-byte and 53 018 sixteen-byte IN completions, all with op 0x81. No other op bytes
occur, and there are no error statuses. This includes both stir windows (15:20:30–15:21:18 and 15:50:22–15:51:27)
and the quiet stretch at 15:35–15:36. **The capture holds no register whose value differs during stirring**, so it
gives no "stirring now" indicator in anything Colorbox reads.

Colorbox does **not** poll `4A0F`, `40C3..40C6`, `4078..407B` or any other register near them during idle.
Inferred: the stir state may live in a register that Colorbox never reads, and this capture cannot show one.
Finding it needs reads of our own, for example a sweep of the `40C0..40CF`, `4070..407F` and `4A00..4A1F`
neighborhoods during a stir. Any such sweep must be read-only.

Timing side note (measured, judged host-side): the `4008`/`400D` poll period moves between about 92 ms and about
80 ms over two stretches. The first runs from 15:16:53 to 15:21:30 and the second from 15:31:44 to 15:33:00. This
raises the per-minute counts by about 7% (for example `400D` 699–707/min against about 649/min). It is not a stir
marker. It starts 3.6 min before stir 1, it shows no change at all around stir 2 (15:50), and the 15:31 stretch has
no stir in it. It lines up with PC-side activity in the notes (15:16:50, 15:20:44, 15:21:18 and the 15:33 check),
so it is Windows timer jitter. Reply latency (median 0.06 ms, 95th percentile about 0.13 ms) shows no change in
either stir window either.

## 3. Other periodic changes / timer state

* **None.** No register counts down or up in the hour. The only candidate counter that is polled, `4A04..4A07`
  (read as 4 bytes every second), stays at 0 throughout, and so does `401E`.
* The stir period is about 29.8 min start to start, and the first run started about 18 min after Ready. That
  contradicts a 30-min timer reset by the 15:02:25.521 stir write, because a reset would have put the first run near
  15:32. *Inferred:* the printer keeps the stir timer itself, free-running from power-on or from an earlier point,
  and rewriting `40C3..40C6` does not restart it. This rests on the user's ear-timed starts (±15 s). It is not
  measured on USB.
* The loop (circulation) did not run, which fits 1438 being in minutes (about 23 h 58 min). The capture gives no
  sign of how much of the loop interval is left.

## 4. Host writes during the idle hour

Measured: from 15:02:27.811 to 16:03:08.853 the **only** host writes are the polling echoes:

* `W 4008=0x11`: 39 340 times, always the value just read.
* `W 4108=0x00` then `W 4108=0x08`: 48 736 pairs.

There were **no** writes to the stir, loop or enable registers, to any maintenance register, or to anything else,
and no EP 0x01 bulk data (the only EP 0x01 transfers are three zero-length ones at 15:02:20). The printer ran both
stirs on its own, with no host command. That matches the driver log, which has no stir line.

## Takeaways for OpenDTF

1. To reproduce Colorbox: at Ready, do a read-modify-write of `4A0F` (set 0x20), then write `40C3=I&FF`,
   `40C6=I>>8`, `40C4=W&FF`, `40C5=W>>8` (stir 30/60). Then do the same for `4A0F` again and write `4078`, `407B`,
   `4079`, `407A` (loop 1438/60). Colorbox writes the loop set again when it logs "open whitinkloop".
2. Nothing in the vendor's idle polling shows "stir running". A UI indicator would need either a new read-only probe
   (an untested hypothesis) or a host-side estimate, which is weak because the timer phase is not known (see §3).
3. Idle polling writes back `4008` and `4108`. Our idle loop does not have to copy those writes to stay compatible;
   this capture gives no evidence either way.
