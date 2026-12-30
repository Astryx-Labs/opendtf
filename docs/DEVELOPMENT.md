# Developing OpenDTF

How to build OpenDTF from source, how it is put together, and what is still being worked on. For what OpenDTF is and how to install it, see the [README](../README.md). Before contributing, read [CONTRIBUTING.md](../CONTRIBUTING.md) and the [source rules](CLEAN_ROOM.md).

## Build from source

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
- **Windows:** OpenDTF uses WinUSB, Windows' own generic USB driver. The installer sets it up for the printer (a checkbox, on by default) with OpenDTF's own driver helper (`OpenDTF.exe --driver-helper install`), which picks Windows' in-box winusb.inf for the printer's USB port. A printer has one driver at a time: with the printer plugged in, this switches it from the Lancelot driver (Cypress CyUSB3) to WinUSB, and Colorbox can't reach it until you switch back. Preferences → Printer → Connection switches either way (the helper's `install` / `restore`; `driver\install-driver.ps1` and `driver\restore-vendor-driver.ps1` are thin wrappers around it; restore puts the Lancelot driver back from Windows' driver store); so do the Start menu entries. See `packaging/windows/README-windows.txt`. The Windows installer isn't code-signed yet, so SmartScreen may warn the first time (More info → Run anyway).
- **Packages:** `packaging/macos/build.sh` builds `OpenDTF.app` and a `.dmg`; `packaging/linux/build.sh` builds an AppImage-ready folder and a tarball; `packaging/windows/build.ps1` builds the installer (with [Inno Setup](https://jrsoftware.org/isinfo.php) 6) and the zip. See [packaging/README.md](../packaging/README.md). How releases are built: [docs/RELEASING.md](RELEASING.md).

## Printer start-up and color profile

- **Start-up: built in.** OpenDTF starts the M1630 Pro with its own generated start-up (board set-up and the print head's drive waveforms), so no USB capture or vendor file is needed. It was checked step for step against the vendor driver's start-up and verified on the printer; see [tools/startup/STARTUP.md](../tools/startup/STARTUP.md). A recorded `startup-script.bin` in the settings folder (`opendtf init --capture … --save-script`) overrides it.
- **Color without a package: built in.** Without a `.pmm`, the app uses OpenDTF's built-in profile for the printer model (`[color] builtin` in its printer profile): `opendtf_rip::builtin_m1630` for the Pro, a 500-number model fitted to the package route, or `opendtf_rip::builtin_m1630_original` for the original M1630, the same model fitted to its Colorbox equipment profile; see [BUILTIN_PROFILE.md](../tools/color/BUILTIN_PROFILE.md). The CLI keeps the old naive conversion by default (`JobOptions::builtin_color`).
- **Your printer's color profile package** (optional). Choose it in the app under Color. If the package was built for a CMYK reference, as the M1630 Pro's is ("ISO Coated v2 (ECI)", Perceptual), OpenDTF converts through that reference and the package's device link the way Colorbox does, and finds the reference itself in the system's ICC folders: `~/Library/ColorSync/Profiles` or `/Library/ColorSync/Profiles` on macOS, `C:\Windows\System32\spool\drivers\color` on Windows, `~/.local/share/icc` or `/usr/share/color/icc` on Linux, OpenDTF's own `profiles` folder, or the package's folder. The ECI's ISO Coated v2 profile is a free download from [eci.org](https://www.eci.org/en/downloads); OpenDTF doesn't ship it. With a profile loaded, the ink cap defaults to 100% (the profile limits the ink itself).

See [hardware.md](hardware.md).

## Safety in the code

OpenDTF moves real hardware: the carriage, the capping station, the ink pump and the film feed.
- Commands that move the printer are **dry runs** on a simulated printer unless you pass `--i-am-at-the-printer`.
- Moves are computed from the printer's live position, within the limits of the calibrated carriage travel. Captured motion is never replayed.
- The ink pump is always switched off on exit and has a time limit.
- OpenDTF never writes to the board's flash memory.
- **Stay at the printer** the first time you run anything. Keep the cover closed and a hand near the power switch.

There is still no warranty (see [LICENSE](../LICENSE)). You use OpenDTF at your own risk.

## Status and roadmap

- **Now supported (from capture 009):** feather as two quality steps, Standard (Colorbox 70) and Fine (Colorbox 100); unidirectional printing; and the automatic cutter (feed 100 mm, cut, pull back 60 mm), also as "Cut film now" in the maintenance panel and `opendtf cut`. Feather values other than 70 and 100 aren't decoded, so they aren't offered.
- **Now supported (from capture 010):** the printer's front-panel buttons and the Film Cutting Switch. While the printer is idle, LEFT / RIGHT move the carriage and DOWN / UP the film (back as freely as forward, from home): a tap moves one step, a held key moves fluidly until it is released (capture 014: one bounded move per hold, stopped with the decoded stop request; the carriage never targets past the calibrated travel, and holding RIGHT to home caps the head 1.5 s later), RETURN brings the carriage home and caps, and ENTER opens an OpenDTF panel menu (nozzle check, head clean, cut film, home & cap). During a print, RETURN then ENTER cancels it safely. The switch runs a manual cut (no film feed) when Preferences → Printer → Panel & cutter → "Manual cutter" is on (off by default). `opendtf watch-keys [--ack]` shows the raw keys. The manual cut is confirmed on the printer; the panel acknowledge during a print job is not yet.
- **Print speeds, the power flush and the clean during long prints** are decoded from captures 011–013 (`tools/capture011/`, `tools/capture012/`, `tools/capture013/`): each speed changes only the printing move's divider, four head-row offsets and the home-ward fire start; the power flush is a 5 s capped pump and an 8.3 s soak before the normal head clean; the vendor's mid-print clean is the normal clean between two passes, every 800 printed passes counted across jobs (its driver's settings). Tested in the simulator; the first live test is a small Medium and Low print, an alignment check, one clean during a print and one power flush.
- **Holiday mode** is the printer firmware's own idle routine: its panel menu offers it when no computer drives the screen. OpenDTF needs no command for it; close the app, or turn off Preferences → Printer → Panel & cutter → "Keep the printer's panel on the ready screen", to reach it from the panel. If the printer is busy with its own routine when OpenDTF connects, the app waits.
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
| `docs/` | Scope, how OpenDTF is built (source rules), the protocol notes |
| `tools/` | Capture analysis scripts and the decoded specs, each with a verify script |
