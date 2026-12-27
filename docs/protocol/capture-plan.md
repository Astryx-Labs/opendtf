# Capture Plan (Phase 1)

Goal: record the vendor software doing **one small, labelled operation per capture**, so we can diff captures against each other.

## Rig options

You need the vendor software running somewhere *once*, only to watch it.

| Option | How | Notes |
|---|---|---|
| **A. Borrowed Windows PC** (simplest) | Install Colorbox + `cyusb3`, plus **Wireshark with USBPcap** | Captures are `.pcapng` with link type `USBPCAP` (249). |
| **B. Linux host + throwaway Windows VM** (best data) | Pass the printer through to the VM; capture **on the Linux host** with `usbmon` (`sudo modprobe usbmon`, then Wireshark on `usbmonN`) | Host-side capture sees everything, including enumeration. The VM is only a capture rig, never your daily workflow. Link type `USB_LINUX_MMAPPED` (220). |
| C. Hardware USB analyzer | Beagle / Cynthion between PC and printer | Most faithful (catches USB 3 timing), costs money. |

`opendtf capture decode` reads both 249 and 220.

## Layer A first: job files (no USB capture needed)

Colorbox sends jobs to `127.0.0.1:9100`, or writes them with **Print to file** (Colorbox manual p4). For every raster test (007–012 below):
1. Print to file, and save the output as `captures/<NNN>-<slug>.job`.
2. Then print to device while Wireshark captures the **loopback** interface (Npcap loopback adapter) with filter `tcp.port == 9100`. Save it as `captures/<NNN>-<slug>-tcp.pcapng`.
3. If both match byte for byte, the job file alone is enough for later tests.

Remember: Colorbox needs its **blue USB dongle** plugged into the capture rig.

## USBPcap settings (learned in capture 004)

Use a large snap length and kernel buffer, or the 2 MiB raster URBs get cut to 64 KB:
`USBPcapCMD.exe -d \\.\USBPcap1 -A -s 4194304 -b 134217728 -o file.pcap`. Check that USBPcapCMD accepts these values before relying on them.

## Before every session

1. Write down the printer state: powered on/off, head parked, ink loaded, film loaded.
2. Start the capture **before** launching Colorbox or plugging in the printer, so it includes enumeration and the handshake.
3. Do exactly **one** thing from the list below, then stop the capture.
4. Save it as `captures/<NNN>-<slug>.pcapng` and fill in `captures/<NNN>-<slug>.toml` (template below).

## Capture list (priority order)

| ID | Operation | Why |
|---|---|---|
| 001 | Plug in + launch software, idle 60 s, quit | Enumeration, handshake, status polling |
| 002 | Same as 001, done twice | Separates constants from counters/timestamps |
| 003 | Nozzle check print | **First replay target (phase 2)** |
| 004 | Head clean: normal | Maintenance command |
| 005 | Head clean: strong (if offered) | Command parameter diff vs 004 |
| 006 | Carriage / feed moves from the UI (each direction, separately) | Motion commands |
| 007 | Print a **10 × 10 mm solid K square**, lowest quality / fastest mode | Smallest real raster job |
| 008 | Same as 007, but **C** | Channel ordering |
| 009 | Same, **M**, **Y**, **W** (one capture each) | Channel ordering |
| 010 | 007 at each resolution / pass setting the UI offers | Mode selection fields |
| 011 | A single **1-pixel vertical line**, then a **1-pixel horizontal line** | Nozzle/weave mapping |
| 012 | 007 shifted 10 mm right on the page | X-offset encoding |
| 013 | Every settings dialog: open, change nothing, close | Read-out of on-board parameters |
| 014 | Cancel a job mid-print | Abort sequence |
| 015 | Error states: lid open, out of film (if safe) | Status bits |

Use simple test images made by us (solid squares, lines), never vendor sample art, so the source image of every raster capture is known exactly.

## Metadata template (`captures/NNN-slug.toml`, committed)

```toml
id = "007"
slug = "solid-k-1cm"
date = "2027-01-05"
rig = "A"               # A / B / C
software_version = "Colorbox-M1630 Pro V1.2"
operation = "Print 1x1cm solid black square, fastest mode"
ui_settings = { resolution = "720x1440", passes = 4, white = "off", bidirectional = true }
source_image = "test-images/solid-k-1cm.png"
printer_state = "ink loaded, film loaded, head parked"
notes = ""
```
