# OpenDTF

**An open-source driver and RIP for DTF printers, for macOS, Windows and Linux.**

OpenDTF drives single-XP600 DTF printers on Cypress FX3 control boards directly over USB. You don't need the vendor's RIP software. The first supported printer is the **Lancelot M1630 Pro** (13" roll). OpenDTF is written in Rust, and its desktop app is built with [Rune](https://github.com/anomalyco/rune).

> [!WARNING]
> **Experimental software. You use it entirely at your own risk.** OpenDTF controls real hardware through a reverse-engineered protocol that no manufacturer documents or supports. It can damage your printer, print head, ink system, cutter, film or other property, void your warranty, or cause injury, and it can waste ink and media. The software is provided "as is", without warranty of any kind, and the authors and contributors accept no liability for any damage or loss. Features, settings and the user interface may change at any time without notice, including in 1.x releases. Read the [Disclaimer](#disclaimer) and [Safety](#safety) before you connect a printer.

> **Status: experimental, but it prints.** On the M1630 Pro, OpenDTF handles start-up and capping, single-pass and 8-pass weave printing in color and white (normal and double white, Standard or Fine feather, bidirectional or unidirectional), nozzle check, head cleaning, film feed, the automatic and manual cutter, and the printer's front-panel buttons. Some printer settings aren't decoded yet; see [what's missing](#whats-missing). Expect rough edges, and read [Safety](#safety) before you connect a printer.

OpenDTF is an independent, [clean-room](docs/CLEAN_ROOM.md) project. It isn't affiliated with any printer manufacturer or RIP vendor, and contains no vendor code, firmware or data.

## Screenshots

| | |
|---|---|
| ![Sheet layout with the print preview](docs/screenshots/workspace.png) | ![Curves over the histogram, live on the photo](docs/screenshots/editing.png) |
| **Workspace:** lay out artwork on the roll, with live ink previews | **Editing:** curves, levels, color and detail, non-destructive |
| ![White underbase modes](docs/screenshots/white.png) | ![Print dialog with ink, film and cost](docs/screenshots/print.png) |
| **White:** six underbase modes, choke and spread, double white | **Print:** passes, time, ink, film and cost before you print |
| ![Shape-aware auto-nest](docs/screenshots/gang-sheet.png) | ![Maintenance panel](docs/screenshots/maintenance.png) |
| **Gang sheets:** shape-aware auto-nest with rotation | **Maintenance:** nozzle check, head cleaning, load ink, cut |

![The light theme](docs/screenshots/light-theme.png)

The screenshots are rendered from the app's built-in demo scenes; `tools/screenshots.sh` regenerates them.

## Features

**Printing**
- Direct USB, with no kernel driver. The board starts up when the app opens and the head is capped when it closes.
- 720 × 1440 dpi, 8-pass weave. White underbase with normal or double white volume.
- Unlimited roll length. Jobs are cropped to the artwork, so position on the sheet doesn't limit the printable width.
- Streaming: prints are RIPped and sent on the fly. No job cache fills your disk.
- Pause, resume and cancel, with a safe abort (pump off, carriage home, head capped).
- Maintenance: nozzle check, head cleaning, load ink, carriage jog, film feed, home and cap.

**RIP and color**
- ICC color management (LittleCMS), working with your printer's own profile package.
- Six white modes (under color, fill, gradient ±, spot channel, inverse), plus choke or spread and per-channel ink limits.
- TIFF spot-white channels ("W1" / "White").
- An artistic halftone generator (dot, line, cross, square, diamond) with knock-out to the garment.

**Built-in image editing** (non-destructive and live)
- Crop, rotate and flip; background removal (color key, magic wand, edge-aware).
- Levels, curves, exposure, contrast, saturation and vibrance; color replace; sharpen and denoise.
- Upscaling for low-resolution art; text.
- Opens PNG, JPEG, TIFF, WebP, GIF, HEIC, SVG and PDF. SVG and PDF stay sharp at any size.

**Gang sheets**
- Multi-select, align and distribute; copies; step and repeat.
- Auto-nest, either by bounding box or by the artwork's shape, with rotation.

**Production**
- Project files (`.odtf`), recent files, autosave and crash recovery, print presets.
- Ink, film, time and cost estimates for every print.
- Preflight warnings (low dpi, semi-transparent pixels, too wide for the printer).

## Install

Download a release from [Releases](https://github.com/Astryx-Labs/opendtf/releases): a `.dmg` for macOS (Apple silicon and Intel, signed and notarized), an installer (`-setup.exe`) or a portable `.zip` for Windows, and an `.AppImage`, `.deb` or tarball for Linux. Or build from source:

```sh
git clone https://github.com/Astryx-Labs/opendtf.git
cd opendtf
cargo run --release -p opendtf-app       # the desktop app
cargo build --release                    # the core crates and the `opendtf` CLI
```

- **Toolchain:** Rust 1.99.1, pinned by `rust-toolchain.toml`. If your shell sets `RUSTUP_TOOLCHAIN`, unset it or use `cargo +1.99.1 …`.
- **Linux:**
  1. Install `libudev-dev` (Debian/Ubuntu) or the equivalent.
  2. Install the udev rule, so the printer works without root:

     ```sh
     sudo cp packaging/linux/70-opendtf.rules /etc/udev/rules.d/ && sudo udevadm control --reload
     ```
- **macOS:** no driver or permission is needed.
- **Windows:** OpenDTF uses WinUSB, Windows' own generic USB driver. The installer sets it up for the printer (a checkbox, on by default), with [libwdi](https://github.com/pbatard/libwdi), the library behind Zadig. A printer that already uses the vendor's driver keeps it; switch it with [Zadig](https://zadig.akeo.ie) to use OpenDTF, and the vendor software can't reach it while it's switched. See `packaging/windows/README-windows.txt`. The Windows installer isn't code-signed yet, so SmartScreen may warn the first time (More info → Run anyway).
- **Packages:** `packaging/macos/build.sh` builds `OpenDTF.app` and a `.dmg`; `packaging/linux/build.sh` builds an AppImage-ready folder and a tarball; `packaging/windows/build.ps1` builds the installer (with [Inno Setup](https://jrsoftware.org/isinfo.php) 6) and the zip. See [packaging/README.md](packaging/README.md). How releases are built: [docs/RELEASING.md](docs/RELEASING.md).

### Printer start-up and color profile

- **Start-up: built in.** OpenDTF starts the M1630 Pro with its own generated start-up (board set-up and the print head's drive waveforms), so no USB capture or vendor file is needed. It was checked step for step against the vendor driver's start-up and verified on the printer; see [tools/startup/STARTUP.md](tools/startup/STARTUP.md). A recorded `startup-script.bin` in the settings folder (`opendtf init --capture … --save-script`) overrides it.
- **Your printer's color profile package** (optional). Choose it in the app under Color. If the package was built for a CMYK reference, as the M1630 Pro's is ("ISO Coated v2 (ECI)", Perceptual), OpenDTF converts through that reference and the package's device link the way Colorbox does, and finds the reference itself in the system's ICC folders: `~/Library/ColorSync/Profiles` or `/Library/ColorSync/Profiles` on macOS, `C:\Windows\System32\spool\drivers\color` on Windows, `~/.local/share/icc` or `/usr/share/color/icc` on Linux, OpenDTF's own `profiles` folder, or the package's folder. The ECI's ISO Coated v2 profile is a free download from [eci.org](https://www.eci.org/en/downloads); OpenDTF doesn't ship it. With a profile loaded, the ink cap defaults to 100% (the profile limits the ink itself).

See [docs/hardware.md](docs/hardware.md).

## Safety

OpenDTF moves real hardware: the carriage, the capping station, the ink pump and the film feed.
- Commands that move the printer are **dry runs** on a simulated printer unless you pass `--i-am-at-the-printer`.
- Moves are computed from the printer's live position, within the limits of the calibrated carriage travel. Captured motion is never replayed.
- The ink pump is always switched off on exit and has a time limit.
- OpenDTF never writes to the board's flash memory.
- **Stay at the printer** the first time you run anything. Keep the cover closed and a hand near the power switch.

There is still no warranty (see [LICENSE](LICENSE)). You use OpenDTF at your own risk.

## What's missing

- **Now supported (from capture 009):** feather as two quality steps, Standard (Colorbox 70) and Fine (Colorbox 100); unidirectional printing; and the automatic cutter (feed 100 mm, cut, pull back 60 mm), also as "Cut film now" in the maintenance panel and `opendtf cut`. Feather values other than 70 and 100 aren't decoded, so they aren't offered.
- **Now supported (from capture 010):** the printer's front-panel buttons and the Film Cutting Switch. While the printer is idle, LEFT / RIGHT move the carriage by the jog step, DOWN / UP move the film by the feed step (back at most 60 mm in a row), RETURN brings the carriage home and caps, and ENTER opens an OpenDTF panel menu (nozzle check, head clean, cut film, home & cap). During a print, RETURN then ENTER cancels it safely. The switch runs a manual cut (no film feed) when Preferences → Printer → "Manual cutter" is on (off by default). `opendtf watch-keys [--ack]` shows the raw keys. The manual cut is confirmed on the printer; the panel acknowledge during a print job is not yet.
- **Not decoded yet:** print speeds (Low / Medium / High), the strong "power" ink flush and holiday mode. These are being decoded from USB captures now.
- **Only one printer so far:** the M1630 Pro. Other single-XP600 FX3 printers probably work with small changes; reports are welcome.

## CLI

```sh
opendtf probe                        # find the printer's board (read-only)
opendtf nozzle-check                 # dry run on the simulated printer
opendtf nozzle-check --i-am-at-the-printer
opendtf clean --i-am-at-the-printer
opendtf travel-test --i-am-at-the-printer   # calibrate the carriage travel
opendtf --help                       # every command
```

## Repository layout

| Path | What it is |
|---|---|
| `crates/opendtf-usb` | USB transport (nusb), the print and maintenance sequences, a simulated board for tests |
| `crates/opendtf-protocol` | Pure protocol: registers, pass and weave geometry, motion limits, panel display |
| `crates/opendtf-head` | XP600 head geometry |
| `crates/opendtf-rip` | Color separation, ICC, white underbase, halftoning, image editing |
| `crates/opendtf-capture` | Reads USBPcap / usbmon captures, for protocol research |
| `crates/opendtf-cli` | The `opendtf` command |
| `crates/opendtf-app` | The desktop app |
| `docs/` | Scope, the clean-room process, the protocol notes |
| `tools/` | Capture analysis scripts and the decoded specs, each with a verify script |

## Disclaimer

OpenDTF is an experimental, community project. By downloading, building, installing or using it, you accept the following:

- **No warranty.** OpenDTF is provided "AS IS", without warranties or conditions of any kind, express or implied, including fitness for a particular purpose, merchantability and non-infringement (Apache License 2.0, section 7). Version numbers, including 1.0 and later, are not a promise of stability, completeness or safety.
- **No liability.** To the maximum extent permitted by law, the authors, contributors and maintainers are not liable for any direct, indirect, incidental, special, consequential or other damages arising from the use of, or inability to use, OpenDTF (Apache License 2.0, section 8). That includes, without limitation:
  - damage to printers, print heads, dampers, pumps, capping stations, cutters, control boards, firmware or other hardware;
  - wasted, spilled or dried ink, film, powder, garments or other materials;
  - head strikes, crashes, clogs, flooding, overheating or fire;
  - lost production, lost profit, lost data, or business interruption;
  - voided manufacturer or dealer warranties and service agreements;
  - injury to people or damage to property.
- **You are responsible for your printer.** You alone decide whether to run OpenDTF on your hardware. Read the [Safety](#safety) section, stay at the printer while it runs, keep a hand near the power switch, and stop immediately if anything sounds, moves or behaves unexpectedly. Don't leave a printer running OpenDTF unattended.
- **Reverse-engineered behavior.** The protocol, motion limits, cutter, pump and maintenance sequences were worked out from observing one printer. Your printer's firmware, board revision, hardware or calibration may differ, and the same commands may then behave differently or unsafely.
- **Things change.** Features, settings, file formats, defaults and the user interface may change, be renamed or be removed in any release without notice. Settings and projects saved by one version may not open in another.
- **Color and output.** Color profiles, ink limits, white layers and print settings are provided as a convenience. Check your output before production runs; you are responsible for the results.
- **Not affiliated.** OpenDTF is not made, endorsed, supported or approved by any printer manufacturer, dealer, print-head maker or RIP vendor. Contacting them for support with OpenDTF installed may not be possible. Product and company names are used only to describe compatibility and remain the property of their owners.
- **Your local laws apply.** Where the law doesn't allow some of these exclusions or limitations, they apply to the fullest extent the law permits.

If you don't accept these terms, don't use OpenDTF.

## Contributing

Contributions are welcome. Read [CONTRIBUTING.md](CONTRIBUTING.md) first, and the [clean-room rules](docs/CLEAN_ROOM.md) in particular.

## License

[Apache License 2.0](LICENSE). See [NOTICE](NOTICE). The license's disclaimer of warranty (section 7) and limitation of liability (section 8) apply in full; see also the [Disclaimer](#disclaimer).

Product names are used only to describe compatibility. They remain the property of their owners.
