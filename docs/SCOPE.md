# OpenDTF — Project Scope

**Goal:** Drive a Lancelot M1630 Pro DTF printer (one Epson XP600 head, Cypress FX3 USB board) from macOS and Linux, with no Windows, no VM and no vendor software at runtime.

**Approach:** Independent reimplementation, reverse-engineered for interoperability, of the two things the vendor's Windows-only stack does:

1. **The driver.** It talks to the printer's control board over USB: status, maintenance, motion and raster data.
2. **The RIP** (what "Colorbox" does). It turns artwork into CMYK + White nozzle data that the board can fire.

It is written in **Rust**, with a **[Rune](https://github.com/anomalyco/rune)** desktop app on top.

---

## 1. What we know today (from the vendor bundle and the user manuals)

| Fact | Source | Implication |
|---|---|---|
| The USB driver is the stock **Cypress `cyusb3`** (v1.2.3.20, 2017), bound to VID `0x04B4` | `USB_Driver/*/cyusb3.inf` (a text install manifest, not code) | The board is a Cypress **EZ-USB FX3** (or FX2) bridge. The driver is a generic pass-through for bulk/control transfers, so **all printer logic lives in the Colorbox app, not in a kernel driver.** On macOS/Linux we need **no kernel driver**: userspace USB through `nusb` (IOKit / usbfs) is enough. |
| The `.inf` lists only Cypress default PIDs (`00F0`, `00F1`, `00F3`, …) | same | The exact PID is unconfirmed. **Phase 0 must read it off the real device.** |
| Colorbox ships as a 32-bit Windows GUI installer (~400 MB) | `file` | It probably bundles ICC profiles, halftone tables and head-calibration data. We treat all of it as a black box (see `CLEAN_ROOM.md`). |
| A second tool `wryxkhj_v2021.08.02.exe` exists | filename only | Probably a board maintenance / parameter tool (the name looks like a pinyin abbreviation). Covered by the same black-box rule. |
| Head: one **Epson XP600** | product name | Public geometry: 6 nozzle rows × 180 nozzles, 180 npi per row, variable-size droplets. Typical DTF channel mapping: C, M, Y, K, W, W. **Verify on the machine.** |
| **Colorbox does not talk USB.** It prints to a raw TCP socket at `127.0.0.1:9100`, or "Print to file" | Colorbox manual p4–5 | The vendor stack has **two layers and two protocols** (see the diagram below). |
| A separate **"M1630 Pro Single XP600_Driver"** app does load ink, cleaning and status | Installation manual p6 | That app is the one that speaks USB to the board, and most likely the one listening on :9100. |
| Status bar shows **"USB2.0"** | Colorbox manual p4–5 | The board runs at High Speed. Bandwidth is fine for one head. |
| Colorbox needs a **blue USB license dongle** | Installation manual p7 | The capture rig needs the dongle. OpenDTF never needs one. |
| Ink order in the UI: **K C M Y W** (mode label "KCMYW") | Colorbox manual p5, p8 | UI order, not necessarily the nozzle-row order on the wire. |
| Resolution shown: **720×1080**. A backed-up mode file is named `…720x1440-4cw…` | Colorbox manual p5/p11; filename | At least two modes exist. "4cw" probably means 4 colors + white. |
| Page: default 11.4 in wide; **max 13 in × 157 in** | Colorbox manual p4 | Film width for the layout canvas. |
| Built-in **cutter** (manual and automatic, infrared mark detection, needs suction) | Colorbox manual p7; install p9 | Automatic cutter decoded in capture 009 (`401E` bit 4, reverse feed `40A1=18`): supported. Manual cutter (Film Cutting Switch, `4A0D` bit 5, capture 010): supported, the same cut without feeds, off by default. Mark detection still open. |

### The vendor stack (inferred from the manuals)

```
 Colorbox (RIP, dongle-locked)
     │  job stream: TCP 127.0.0.1:9100   ──or──   "Print to file"
     ▼
 "M1630 Pro Single XP600_Driver" app  (+ maintenance: clean, load ink, status)
     │  USB 2.0 bulk via cyusb3
     ▼
 Cypress FX3 board → XP600 head, motors, cutter, suction
```

This is good news. **Layer A** (the job format) can be collected **with no USB capture at all**: use "Print to file", or capture loopback TCP :9100. The output files are deterministic, so they are ideal for decoding the raster encoding. **Layer B** (USB) is then mostly "how layer A gets framed onto the wire", plus the maintenance commands. OpenDTF replaces both layers.

### The biggest unknown (project risk #1)

The USB **command and raster protocol** between Colorbox and the board is proprietary and undocumented. Every downstream milestone depends on learning it. We learn it only by **observing traffic** (USB captures of the vendor software driving the real printer), never by disassembling vendor binaries.

### Risk #2: FX3 firmware loading (RESOLVED 2026-12-18: the board enumerates as 04B4:00F1 with its own firmware, so no host upload is needed)

If the board enumerates as `04B4:00F3` (the FX3 bootloader), the host uploads the firmware at every power-on, and that firmware lives inside the Colorbox install. In that case OpenDTF must **load the firmware from the user's own vendor install at runtime** and must never ship it in this repo. Phase 0 settles this.

---

## 2. In scope

| Area | Deliverable |
|---|---|
| USB transport | Device discovery, descriptor dump, claim interface, bulk/control I/O on macOS and Linux (`opendtf-usb`) |
| Protocol research tooling | pcap/pcapng reader for **USBPcap** (Windows) and **usbmon** (Linux) captures, transfer decoder, diffing, replay (`opendtf-capture`) |
| Protocol implementation | Typed commands: handshake, status, head clean, nozzle check, carriage/feed, print job start/stop, raster bands (`opendtf-protocol`) |
| Head model | XP600 geometry, channel map, pass/weave planning, nozzle masking (`opendtf-head`) |
| RIP | Load PNG/TIFF (PDF later), ICC color management (`lcms2`), CMYK separation with GCR, **white underbase** from alpha with choke, ink limits, multi-level error-diffusion halftoning, band assembly (`opendtf-rip`) |
| CLI | `probe`, `capture decode`, `capture replay`, `rip`, later `print` (`opendtf-cli`) |
| Desktop app | Rune app (`opendtf-app`) with the feature set the vendor UI offers (from the manual): layout on film up to 13 in wide (place, copy, align, rotate, spacing), **white modes** (under color / fill all / gradient ± / spot channel from TIFF / inverse), white volume normal/double, **inflation** (choke/spread), feather %, per-channel ink volume, mirror, uni/bidirectional, cutter settings, job history with reprint, live status, motion toolbar, maintenance (head clean, power flush, nozzle check, load ink, holiday mode) |
| Packaging | macOS `.app` (signed later), Linux AppImage/deb plus **udev rule** for non-root USB access |

## 2b. Product goal: beat the vendor RIP (decided 2026-12-18)

OpenDTF must have **every feature of the vendor RIP, plus more tools and control**, and look like professional RIP software. Features are matched, not the look.

**Parity checklist** (vendor manual): ✅ done in app · 🔜 next · ⏳ needs the direct USB driver

| Area | Features |
|---|---|
| Sheet | ✅ roll and sheet sizes, custom width/length, inch and mm units, unlimited roll length (vendor: 159 in), print-width check against the calibrated carriage travel |
| Placement | ✅ many items, drag-move, resize, multi-select, align/distribute icons, duplicate, rotation, copies ("+ n"), step and repeat, auto-nest (MaxRects boxes or shape-aware, with rotation) · 🔜 snapping |
| Input | ✅ PNG, TIFF, JPEG, WebP, GIF, HEIC, SVG and PDF (vector re-rasterized on resize), TIFF spot channel "W1"/"White", embedded ICC |
| White | ✅ the 6 modes (under color / fill all / gradient ± / spot / inverse), inflation (choke ↔ spread), white volume normal/double, "no white" |
| Ink / color | ✅ per-channel ink cap and volume, ICC (lcms2) with the printer's profile, rendering intent · 🔜 live color chart check |
| Output | ✅ print, mirror, pause/resume and cancel, jog/feed (reverse up to 60 mm from the CLI), Home & cap, maintenance panel (clean, power flush, nozzle check, load ink, cut film now), print speed High / Medium / Low (captures 011–012), head cleaning between passes during long prints, every N printed passes across jobs like Colorbox's 800, at safe points (capture 012), projects, presets, feather Standard (70) / Fine (100), bidirectional / unidirectional, automatic cutter (capture 009), front-panel keys and panel menu, manual cutter from the Film Cutting Switch (capture 010) · 🔜 needs a capture: other feather values; the vendor's automatic clean interval (capture 012 §4.4). Holiday mode is the printer's own panel routine |

**Beyond the vendor:**
- **Built-in image editing** (no Photoshop): crop, rotate/flip, background removal (color key, magic wand, edge-aware), levels/curves, brightness/contrast/saturation, color replace, sharpen/denoise, upscale for low-dpi art, text overlay (✅ all done).
- **Artistic halftone generator** for DTF designs: dot / line / cross / square / diamond screens, adjustable LPI, angle and dot gain, with "knock out to garment" (let the shirt color show through). Lighter, more breathable transfers and vintage looks. This is separate from the printer halftoning in `opendtf-rip`.
- **More control:** live per-ink preview and coverage stats (✅ done), ink-cost and time estimates (✅ done), pre-flight warnings (low dpi, semi-transparent pixels that would print white).

## 3. Out of scope (for v1)

- Disassembling, decompiling or copying any vendor binary, firmware, ICC profile or table (see `CLEAN_ROOM.md`).
- Reflashing or modifying the printer's board firmware.
- Changing head waveform or voltage. We do not touch these until the protocol is fully understood, because getting them wrong can **destroy a printhead**.
- Other printers or boards (the architecture keeps the door open; see §6).
- Windows support (the vendor already covers it).
- Shaker/oven control and RIP-server networking.

---

## 4. Architecture

```
                ┌────────────────────────── opendtf-app (Rune) ───────────────────────────┐
                │  status · queue · layout/nesting · preview · maintenance                │
                └───────────────┬───────────────────────────────────┬─────────────────────┘
                                │                                   │
                       ┌────────▼────────┐                 ┌────────▼────────┐
  opendtf-cli ───────▶ │  opendtf-rip    │ ── bands ─────▶ │ opendtf-protocol│
                       │ ICC · separation│                 │ typed commands  │
                       │ underbase · HT  │                 │ job state mach. │
                       └────────┬────────┘                 └────────┬────────┘
                                │ uses                              │ Transport trait
                       ┌────────▼────────┐                 ┌────────▼────────┐
                       │  opendtf-head   │                 │  opendtf-usb    │── nusb ──▶ FX3 board
                       │ XP600 geometry  │                 │ IOKit / usbfs   │
                       │ weave · masks   │                 └─────────────────┘
                       └─────────────────┘
  opendtf-capture: pcap → transfers → diff/replay   (research only; feeds docs/protocol/)
```

Design rules:

- **The protocol crate is pure.** It encodes and decodes bytes and owns no I/O, so it can be tested byte-for-byte against captures ("golden tests").
- **Transport is a trait.** Real USB, a capture-file mock and a dry-run logger all implement it, so the app can run without a printer attached.
- **Safety interlocks** live in `opendtf-protocol`: the motion and maintenance commands that can cause physical damage need an explicit, typed confirmation in the API.

---

## 5. Phased plan

Each phase ends in something that runs on a Mac with the printer attached.

| # | Phase | Exit criterion | Needs Windows? |
|---|---|---|---|
| **0** | **Recon** | `opendtf probe` prints the VID/PID, configuration, interfaces and endpoints. Bootloader-vs-app question answered. udev rule written. | No |
| **1** | **Capture campaign** | **1a:** "Print to file" outputs plus loopback :9100 captures for the test images (layer A). **1b:** USB captures of the driver app for each operation in `docs/protocol/capture-plan.md` (layer B). `opendtf capture decode` turns each one into a readable log. | **Yes, once.** A borrowed PC with the blue dongle, or a temporary VM used *only* as a capture rig. |
| **2** | **Replay** | `opendtf capture replay` sends a recorded nozzle check from the Mac and the printer prints it. **This is the first "it works on macOS" moment.** | No |
| **3** | **Protocol spec + encoder** | `docs/protocol/PROTOCOL.md` documents every message seen. `opendtf-protocol` regenerates captured jobs **byte-identically** from their source images (golden tests). Status polling, head clean and nozzle check run as typed commands. | No (more captures if gaps appear) |
| **4** | **RIP v1** | PNG with alpha → CMYK + choked white underbase → halftone → weave → print. Ink limits and a basic ICC path through lcms2. | No |
| **5** | **Rune app v1** | Status, queue, drag-and-drop layout on the film width, layer preview, maintenance buttons. | No |
| **6** | **Quality** | Custom ICC profiling workflow (print target, measure, build profile), variable-dot halftoning, banding compensation, bidirectional alignment. | No |
| **7** | **Packaging** | macOS `.app` / dmg, Linux AppImage + udev, docs. | No |

**The critical path is phases 1 → 3.** Everything in the RIP (phase 4) except band encoding can be built and tested in parallel, without the printer.

---

## 6. Extensibility (later, not v1)

Other DTF and UV printers built on the same Chinese control boards (often FX3-based) may speak the same or a similar protocol. The `opendtf-protocol` crate should model a board profile (`BoardProfile`) rather than hard-code the M1630, so new profiles can be added from captures.

---

## 7. Open questions to settle in phase 0 and 1

> **Update 2026-12-18 (vendor data, see `protocol/vendor-data-notes.md`):**
> - **Q4 answered:** modes 720×1080 (ML and SML), 720×1440 and 720×2160 (SML); the tuned mode is 720×1440, **8 pass, bidirectional**.
> - **Q5 answered:** 3 drop states (none / 5 pl / 7.5 pl), so **2 bits per nozzle**.
> - **Q7 mostly answered:** motion and cleaning calibration is an init script of **register operations downloaded to the board**. OpenDTF reads the board's state and leaves it alone.
> - **New fact:** the board is **register-addressed** (main board 0x40xx, head board 0x41xx/0x42xx) with write/OR/AND/poll primitives. So the USB protocol probably carries register ops plus a raster data stream.
> - **Still open, and now the critical unknown:** the USB framing of one register op, and the raster stream format. Captures (phase 1b) are still needed for this; the data files can't show it.

1. The exact USB PID, and whether the board needs a host firmware upload. (The manuals don't say.)
2. Which endpoints carry commands, raster data and status.
3. Does the board receive halftoned, **pre-weaved** nozzle data (most likely), or does it do any weaving itself?
4. Supported resolutions and pass counts. 720×1080 and 720×1440 are seen so far; pass counts are unknown. How is a mode selected?
5. Droplet sizes: 1-bit or 2-bit per nozzle?
6. Channel order on the wire and the physical channel → ink mapping.
7. Is any calibration (bidirectional offset, feed step, head voltage) stored on the board? Can we read it out, so we never need to set it?
8. Is there a handshake, a checksum or any vendor/license lock in the protocol? (The dongle locks Colorbox, the RIP. Nothing in the manuals says the *printer* is locked.)
9. Is the "Print to file" / :9100 job stream byte-for-byte what the driver app sends over USB, or does the driver app re-encode it?
10. Which settings (feather, ink volume, cutter, direction) end up in the job stream, and which are sent as separate commands? **Answered for feather, direction and the automatic cutter (capture 009):** none is a separate command; the driver applies them in the job (weave step, pass direction and return moves, the cut sequence after the last pass).

---

## 8. Legal note (not legal advice)

Reverse engineering **for interoperability** with hardware you own is generally protected: US 17 U.S.C. §1201(f) and *Sega v. Accolade*; EU Software Directive 2009/24/EC Art. 6. The source rules in `CLEAN_ROOM.md` keep the project on firm footing: no vendor software is disassembled, the protocol comes from **observed behavior** (USB traffic) and **public facts**, and no vendor code, firmware or file enters the repository. Some functional values come from the owner's vendor data, re-expressed in OpenDTF's own format and documented (`CLEAN_ROOM.md`, "What this means"). Avoid vendor trademarks ("Colorbox", "Lancelot") in the project name and branding. Using them descriptively ("compatible with the M1630 Pro") is fine.
