# Clean-Room Rules

OpenDTF is a clean-room implementation. These rules apply to all contributors, human or AI.

## Two roles

| Role | May look at | Produces |
|---|---|---|
| **Observer** (spec writer) | The printer's behavior: USB traffic captures, physical output, the vendor software's **UI** and user-visible settings, public datasheets (Epson XP600, Cypress FX3), public docs | `docs/protocol/*.md`: plain-language specs of messages, fields and sequences. Raw captures go in `captures/` (git-ignored). |
| **Implementer** | **Only** the specs in `docs/`, public datasheets and this repo | Code in `crates/` |

One person can fill both roles at different times, but the spec is the only channel between them. If an implementer needs to know something, the observer captures it and writes it down first.

## Never

- Disassemble, decompile or debug any vendor executable or DLL (`Colorbox*.exe`, `wryxkhj*.exe`, their installed files), or any board firmware.
- Copy vendor files into the repo: binaries, firmware, ICC profiles, halftone/dither tables, waveform data, calibration files, images or icons.
- Paste byte dumps of vendor *program files* into issues, chats or prompts. (Dumps of **USB traffic** are fine; that is observed behavior.)
- Use vendor trademarks as the project or product name.

## Allowed

- Install and **run** the vendor software on a capture rig, and use its UI normally.
- Record USB traffic (USBPcap, Wireshark, Linux `usbmon`, or a hardware analyzer).
- Read **text install manifests** for plain facts such as USB IDs (e.g. the `cyusb3.inf` VID/PID list). Cypress publishes that driver.
- Read public Epson / Cypress / Infineon datasheets and SDK docs.
- Print test patterns and measure the output.

## Firmware special case

If the board turns out to need a host-uploaded FX3 firmware image, OpenDTF will **locate and load it at runtime from the user's own vendor installation** (the user supplies the path). The image is never committed, redistributed or analysed.

## Provenance

Every protocol fact in `docs/protocol/PROTOCOL.md` cites the capture it came from (`captures/<id>`) or the public document it came from. The capture metadata (`captures/<id>.toml`) is committed. The raw capture (`.pcap`/`.pcapng`) is not, because it may contain vendor-generated data.

## Consulted vendor data (decision of 2026-12-18)

The project owner chose to speed up research by consulting vendor **data** files from their own backup of the software that shipped with the printer: the board init script, the cleaning parameters, the register bit maps, and the print-mode calibration (`.pmm`). The facts taken from them, and exactly which files, are recorded in `protocol/vendor-data-notes.md`.

What still holds:
- Vendor **programs** (`.exe`, `.dll`, firmware) are **not** disassembled, decompiled or debugged.
- No vendor file, or substantial verbatim excerpt of one, is committed. The notes are factual summaries (register names and addresses, mode parameters), which interoperability needs.
- Vendor files the user owns (e.g. the init script) may be **read at runtime** from a path the user supplies, as with `opendtf board-script`. They are never bundled.

Consequence: OpenDTF is a **"clean-room for code, informed by the owner's vendor data"** project, not a strict two-team clean room. State this honestly if the project is ever published.
