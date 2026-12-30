# OpenDTF

[![CI and release](https://github.com/Astryx-Labs/opendtf/actions/workflows/pipeline.yml/badge.svg?branch=main)](https://github.com/Astryx-Labs/opendtf/actions/workflows/pipeline.yml)
[![Latest release](https://img.shields.io/github/v/release/Astryx-Labs/opendtf?include_prereleases&sort=semver&label=release)](https://github.com/Astryx-Labs/opendtf/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/Astryx-Labs/opendtf/total?label=downloads)](https://github.com/Astryx-Labs/opendtf/releases)
[![License: AGPL v3](https://img.shields.io/badge/license-AGPL%20v3-blue)](LICENSE)
![Platforms: macOS, Windows, Linux](https://img.shields.io/badge/platforms-macOS%20%7C%20Windows%20%7C%20Linux-informational)
![Built with Rust](https://img.shields.io/badge/built%20with-Rust-orange?logo=rust)
[![Last commit](https://img.shields.io/github/last-commit/Astryx-Labs/opendtf)](https://github.com/Astryx-Labs/opendtf/commits/main)

**DTF artwork prep for any printer, and a complete RIP for the Lancelot M1630 Pro.**

Free and open source on macOS, Windows and Linux. Knock out, halftone and nest designs, then export gang sheets for any DTF printer or vendor, or print directly to a Lancelot M1630 Pro.

OpenDTF is an independent project, not affiliated with Lancelot or Colorbox. The printer support is an independent implementation, reverse-engineered for interoperability, with no vendor code or files ([how](docs/CLEAN_ROOM.md)).

**[Download for macOS](https://github.com/Astryx-Labs/opendtf/releases/latest)** · **[Download for Windows](https://github.com/Astryx-Labs/opendtf/releases/latest)** · **[Download for Linux](https://github.com/Astryx-Labs/opendtf/releases/latest)** · **[User guide (PDF)](docs/OpenDTF-User-Guide.pdf)**

![OpenDTF: lay out artwork on the roll, with a live print preview and ink use](docs/screenshots/workspace.png)

## Why OpenDTF

- **Use the computer you already have.** Native on Mac (Apple silicon and Intel), Windows 10 and 11, and Linux.
- **Plug in and print.** OpenDTF starts the printer itself, with its own USB driver. No Windows PC, vendor software or setup files needed.
- **One app, no length limits.** Lay out, RIP and print in one window. Prints stream to the printer, so a gang sheet can be as long as your roll.
- **Export for any DTF printer or vendor,** with no printer connected. Or turn the printer tools off and only design.
- **Halftones, knockouts and image editing** for softer, lighter prints, previewed live on the shirt color.
- **Customer proofs, quotes and shirt sizes.** Price a sheet, send a proof, fit a design to each shirt size.
- **Scheduled maintenance.** Head clean, nozzle check and film feed at set times, only when the printer is idle. Thanks to Ben for the idea.
- **Stays up to date by itself.** Signed updates install when you restart or quit, never while printing.
- **Open source,** built in Rust, under the GNU AGPL v3.

## OpenDTF, Colorbox and NXRIP

Colorbox Pro v1.2 is the RIP and driver bundle that ships with the M1630 Pro. NXRIP is a newer DTF RIP for Windows and Apple-silicon Macs; for the M1630 Pro it makes a file that the printer's Windows software prints.

| | Colorbox Pro v1.2 | NXRIP 2.0 (Windows), 0.1.8 (Mac), public test | OpenDTF |
|---|:---:|:---:|:---:|
| **macOS** | — | Apple silicon | ✓ Apple silicon and Intel |
| **Linux** | — | — | ✓ |
| **Windows** | ✓ | ✓ | ✓ |
| **Prints to the M1630 Pro directly from Mac or Linux** | — | — (file output; prints through the printer's Windows software) | ✓ (own USB driver) |
| RIP and printer control in one app | — (RIP plus a separate driver program) | — (not M1630 Pro) | ✓ |
| Open source, free for good | — (comes with the Lancelot printer) | — (free during public testing) | ✓ (AGPL v3) |
| 720 × 1440 dpi weave, CMYK + white | ✓ | ✓ | ✓ |
| White modes: under color, fill, gradient ±, spot channel, inverse | ✓ | ? | ✓ |
| White ink volume: normal or double | ✓ | ? | ✓ |
| Choke and spread (white inflation) | ✓ | ? (Epson only) | ✓ (with a one-strip choke test print) |
| Feathering | ✓ | — (Hoson only) | ✓ (Standard and Fine) |
| Bidirectional or unidirectional printing | ✓ | — (Hoson only) | ✓ |
| Automatic and manual film cutter | ✓ | — (not M1630 Pro) | ✓ |
| Printer color profiles (`.pmm`) with the ISO Coated v2 reference | ✓ | — (its own color settings) | ✓ |
| Accurate color with no profile files (built-in M1630 profile) | — | ? | ✓ |
| Per-channel ink volume, mirror | ✓ | ? | ✓ |
| Nozzle check, head cleaning, power ink flush, load ink, film feed, carriage jog | ✓ | — (not M1630 Pro) | ✓ |
| Head cleaning during long prints, between passes, in register | ✓ (every 800 passes) | — (not M1630 Pro) | ✓ (every N passes, or on request) |
| The printer's front-panel buttons | ✓ | — (not M1630 Pro) | ✓ |
| Contour (true-shape) nesting | ? | ✓ | ✓ |
| Upscaling for low-resolution art | ? | ✓ (AI) | ✓ |
| Background removal | ? | ✓ (AI; eyedropper color) | ✓ (color, several areas per design, magic wand, edges) |
| Built-in image editing (curves, levels, color, detail) | ? | ? | ✓ |
| Text tool | ? | ? | ✓ |
| Freeform size: any exact width × height, text stays sharp | — | ? | ✓ |
| Shirt-size presets (fit a design to a shirt size, one copy per size) | — | ? | ✓ |
| Unlimited print length (streamed, no job files) | — (159 in max) | ? | ✓ |
| Ink, film, time and cost per print | ? | ? | ✓ |
| Ghost pixel check and one-click fix | ? | ? | ✓ |
| Export designs and gang sheets for other printers and transfer vendors | — | ? | ✓ |
| Customer proofs (the design on the shirt, with size, price and approval line) | — | ? | ✓ |
| Selling prices and quotes from the cost estimate | — | ? | ✓ |
| Job queue (reorder, pause before each job, stops safely on errors) | ? | — (Hoson only) | ✓ |
| Print history with reprint | ? | ? | ✓ |
| Hot folder (files saved into a folder join the queue) | ? | ✓ | ✓ |
| Snapping, smart guides and grid | ? | ? | ✓ |
| Undo for print settings (white, ink, speed, media…) | ? | ? | ✓ |
| Help › Export support bundle (logs, no personal data) | ? | ? | ✓ |
| Live halftones (dots, lines, cross, grid) | — | ✓ | ✓ |
| Elliptical, diamond and FM halftone dots | — | ? | ✓ |
| Halftone fade curve (black point, gamma, white point) | — | ? | ✓ |
| LPI test sheet (finds the finest screen your film holds) | — | ? | ✓ |
| Black, white and color knockouts to the garment | — | ✓ (black) | ✓ |
| Halftoned white underbase (lighter, softer large prints) | — | ? | ✓ |
| Live preview on the garment color (thin white shows the shirt through) | — | ? (light or dark background preview) | ✓ |
| Open folders, ZIP files and multipage PDFs in one go | ? | ✓ | ✓ |
| Print speed (Low / Medium / High) | ✓ | — (Hoson only) | ✓ (both directions) |
| Printer start-up: from power-on / printer already on | ≈ 66 s / ≈ 11 s | — (not M1630 Pro) | ≈ 64 s / ≈ 10 s |
| White ink stirring and circulation timing | — (fixed in a config file) | — (not M1630 Pro) | ✓ (Settings › Maintenance) |
| Two-way alignment per speed | ✓ (factory-mode calibration) | — (not M1630 Pro) | ✓ (in Settings, Medium aligned out of the box) |
| Waste ink bottle estimate | ? | ? | ✓ (learns your fill rate) |
| Updates itself | ? | ? | ✓ (signed, never while printing) |


✓ offered · — not offered · ? not listed by the vendor. NXRIP details are from [nxrip.com](https://nxrip.com/) (checked December 21, 2026); its direct printer controls are for Hoson printers. Colorbox details are from its manual and settings. Corrections are welcome.

## Artwork prep compared

From each product's own pages, December 2026. "?" means the pages don't say.

| Feature | [ActionSeps DTX](https://actionseps.com/actionseps-dtx-live-web-app-separation-software-and-photoshop-plugin-dtf-dtg-halftones/) | [DTPrep Web](https://dtprep.com/) | [Fiery Digital Factory DTF](https://www.fiery.com/products/digital-factory-dtf/) | OpenDTF |
|---|---|---|---|---|
| Halftone dot shapes | 5 (circle, ellipse, diamond, square, line) | 2 (round, line) | Per-ink shape (list not published) | 8 (round, ellipse, diamond, square, line, cross, grid, FM) |
| Halftone frequency | 15–55 lpi | ? | Per ink (range not published) | 15–65 lpi |
| Halftone angle | ✓ | ? | ✓ (per ink) | ✓ |
| Fade / tone control | Levels, histogram, gamma | Shadow color boost | Separation and underbase curves | Fade curve (black point, gamma, white point) and presets |
| Knock out the shirt color | ✓ (white, color or black shirt) | ✓ (any color) | ✓ (black, white or colored shirt; click a color) | ✓ (any color; pick it from the sheet) |
| Preview on the shirt color | ✓ | ? | ✓ (background image) | ✓ |
| White underbase choke | ✓ (0–2 px) | ? | ✓ | ✓ (choke and spread, with a one-strip choke test print) |
| Halftoned white underbase | ? | ? | ? | ✓ |
| Halftone test sheet | Downloadable LPI sheet | ? | Choke and ink charts, no LPI sheet | Built-in LPI test sheet and white choke test |
| Export for other printers or vendors | ✓ (PNG; white as a separate layer or channel) | ✓ (PNG, no semi-transparent pixels) | ✓ (PDF) | ✓ (PNG or TIFF, 300 dpi, vendor check) |
| Gang sheets | ✓ | ? | ✓ | ✓ |
| Prints directly to a DTF printer | — | — | ✓ (many models, licensed per printer) | ✓ (Lancelot M1630 Pro) |
| Runs on | Browser; Photoshop on Mac and Windows | Browser | Windows only | macOS, Windows, Linux |
| Needs Photoshop | No (plugin optional) | No (plugin optional) | No | No |
| Price | $7.48/month or $48/year | $50/year (web) | From $445 | Free, open source |

## Everything else in OpenDTF

**Built-in image editing** (non-destructive and live)
- Crop, levels, curves, color, sharpen, denoise and upscaling.
- Background removal by color, magic wand or edges. Shift-click adds another area.

**Text**
- Every installed font, sized to an exact W × H and kept sharp.
- Opens PNG, JPEG, TIFF, WebP, GIF, HEIC, SVG and PDF. One-click ghost pixel removal.

**Halftones and knockouts**
- One Halftone & knockout panel: pick the shirt, then Solid, Halftone, Knockout or Both.
- Eight dot shapes, a fade curve, and a halftoned white underbase.
- Printer › Print LPI test sheet… finds the finest screen your film holds.

**Gang sheets**
- Import folders, ZIP files and multipage PDFs. 'Logo 6 copies.png' sets the quantity.
- Shirt sizes: Adult and Youth built in; add your own in Settings › Media & layout › Shirt sizes.
- Auto-nest by true shape, with snapping and a grid.

**Export for other printers and vendors**
- File › Export… (⌘E): PNG or TIFF, sRGB on a transparent background, 300 dpi (or 150 / 600).
- Gang sheets re-nested for 13, 22 or 24 in or a custom width, with a vendor check first.

**Customer proofs and pricing**
- File › Customer proof…: the design on the shirt, with size, price and an approval line.
- Set prices in Settings › Costs & pricing. The status bar shows the sheet's price and a quote.

**Production**
- Projects, autosave, presets, and safe pause and cancel.
- Scheduled maintenance (Settings › Printers › Maintenance) and **Printer menu › Full maintenance**.
- Windows, advanced: give OpenDTF and Colorbox each a USB port (Settings › Printers › M1630 › USB driver › Ports…).

## Screenshots

| | |
|---|---|
| ![Curves over the histogram, live on the photo](docs/screenshots/editing.png) | ![White underbase modes](docs/screenshots/white.png) |
| **Editing:** curves, levels, color and detail | **White:** underbase modes, choke and spread |
| ![Print dialog with ink, film and cost](docs/screenshots/print.png) | ![Shape-aware auto-nest](docs/screenshots/gang-sheet.png) |
| **Print:** time, ink, film and cost before you print | **Gang sheets:** shape-aware auto-nest |
| ![The printer menu: film and carriage moves, maintenance](docs/screenshots/maintenance.png) | ![Settings: automatic head cleaning, scheduled maintenance and maintenance](docs/screenshots/settings.png) |
| **Printer menu:** moves, nozzle check, cleaning, cut | **Settings:** grouped by task |
| ![Switching the printer between OpenDTF and the Lancelot driver](docs/screenshots/windows-driver.png) | ![The light theme](docs/screenshots/light-theme.png) |
| **Windows driver switch** (only on a PC that also runs Colorbox) | **Light theme** |

## Printers

Each printer has a [printer profile](docs/PRINTER-PROFILES.md) with a status of Stable, Beta or Alpha.

- **Lancelot M1630 Pro** (13" roll, single Epson XP600 head): Stable, fully supported.
- **Lancelot M1630 (original)**: Alpha. Tested on a real M1630 by its owner; print quality is still being fine-tuned. Choose **M1630** on first launch or in Settings › Printers › M1630, and run Measure… first. The cutter stays off. Thanks to Benjamin Freedman for the captures.
- **Epson ET-2800 Series** (ET-2800, ET-2803): Alpha. Printed with OpenDTF's own driver over Wi-Fi, no Epson software: status and ink levels, Letter or A4, Mirror for sublimation, and a color set for Hiipoo sublimation ink. Not yet: USB on Windows, nozzle check and head cleaning. Add it in Settings › Printers › Add a printer…, then print a test page first.
- **Sister models:** B Transfer's and other rebrands are likely the same machine, but untested. If you have one, please [tell us how it goes](https://github.com/Astryx-Labs/opendtf/issues).

## Install

Downloads are on the **[Releases](https://github.com/Astryx-Labs/opendtf/releases/latest)** page.

### 1. Install OpenDTF

**Windows 10 and 11.** Open **PowerShell** (Start menu → type "PowerShell"), paste this line and press Enter:

```powershell
irm https://github.com/Astryx-Labs/opendtf/releases/latest/download/install.ps1 | iex
```

- It asks which printer you use: **1) M1630 Pro** (default), **2) M1630** (alpha) or **3) None, I only design**. A printer choice installs its USB driver; Windows asks for permission once.
- Prefer a regular installer? Download `OpenDTF-…-windows-x86_64-setup.exe` from the release. It isn't code-signed, so Windows warns before it runs: see [Windows warnings](docs/WINDOWS.md#download-warnings-edge-and-smartscreen). A portable `.zip` is there too.
- Full guide: **[OpenDTF on Windows](https://opendtf.dev/docs/windows)** ([small laptops](https://opendtf.dev/docs/windows#small-laptops-intel-n95-n100-and-similar)).

**macOS.** Open the `.dmg` and drag OpenDTF to Applications. Signed and notarized by Apple.

**Linux.** Use the `.AppImage`, the `.deb` or the tarball. The `.deb` and the tarball's `install.sh` set up USB access.

### 2. First launch

The first time you open OpenDTF, it asks one question:

![Welcome to OpenDTF, with the choices numbered](docs/guide/img/annotated-welcome.jpg)

1. **M1630 Pro:** printing and maintenance, plus design and export.
2. **M1630 (alpha):** the original M1630 (see [Printers](#printers)).
3. **No printer:** design and export only, with no printer menus or driver.
4. **Keep OpenDTF up to date automatically:** on by default (see [Updates](#updates)).
5. **Continue.** Change any of it later in Settings.

### 3. Connect the printer

1. Plug the printer into USB and switch it on.
2. OpenDTF finds and starts it. The printer runs its own routine first (about a minute).
3. The printer button at the top right reads **M1630 Pro ready**. Click it for moves and maintenance.
4. Not an M1630 Pro, or printing the full width? Run **Settings › Printers › Calibration › Measure…** once.

![The workspace, with its areas numbered](docs/guide/img/annotated-overview.jpg)

Color works out of the box with the **built-in M1630 Pro profile** and **built-in M1630 profile** ([details](tools/color/BUILTIN_PROFILE.md)). OpenDTF never loads a profile on its own. To use your printer's `.pmm` package or an `.icc` profile, load it under **Color › Printer › Load…**. For system printers, use an RGB profile made for your ink and paper; if you don't have one, print without it.

Read [Safety](#safety) and the [Disclaimer](#disclaimer) before your first print.

### Windows: Colorbox on the same PC

Only for a PC that also runs Colorbox. A printer has one USB driver at a time: OpenDTF's or Colorbox's. While OpenDTF's driver is on, Colorbox can't print to it. Switch any time in **Settings → Printers → M1630** ([screenshot](docs/screenshots/windows-driver.png)). **Close Colorbox before you switch**, or Windows asks for a restart.

Switching often? Give each program its own USB port and move the cable. See [OpenDTF on Windows](https://opendtf.dev/docs/windows#switching-between-opendtf-and-colorbox).

### Updates

OpenDTF checks GitHub once a day. With **Install updates automatically** on (the default), signed stable releases install when you restart or quit, never while the printer is busy. Windows 1.4.0 must install 1.5 by hand once. `.deb` and tarball installs show a notice instead. Change it in **Settings → Updates**. To build from source, see [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md).

## Safety

OpenDTF moves real hardware: the carriage, the capping station, the ink pump, the film feed and the cutter.
- **Stay at the printer while it runs,** especially the first time. Keep the cover closed and a hand near the power switch.
- Keep hands clear of the carriage. OpenDTF switches the pump off on every exit.
- If anything sounds, moves or looks wrong, switch the printer off.

**What OpenDTF changes:** nothing in the printer's firmware or flash memory (where it keeps its own settings and counters). On Windows, the printer's USB driver, from Lancelot's to OpenDTF's (WinUSB): Colorbox can't print while it's on; switch back in Settings › Printers › M1630, or say Yes when you uninstall. Mac: nothing. Linux: one udev rule. Colorbox stays installed as it was. As far as we know, nothing OpenDTF sends stays on the printer after you switch it off. OpenDTF isn't made or supported by Lancelot, which recommends its own software. If your printer is under warranty, ask your dealer before you install. [More](docs/guide/OpenDTF-User-Guide.html#what-opendtf-changes)

## Disclaimer

OpenDTF is an independent, community project. By downloading, building, installing or using it, you accept the following:

- **No warranty.** OpenDTF is provided "AS IS", without warranties or conditions of any kind, express or implied, including fitness for a particular purpose, merchantability and non-infringement (GNU AGPL v3, section 15). Version numbers, including 1.0 and later, are not a promise of stability, completeness or safety.
- **No liability.** To the maximum extent permitted by law, the authors, contributors and maintainers are not liable for any direct, indirect, incidental, special, consequential or other damages arising from the use of, or inability to use, OpenDTF (GNU AGPL v3, section 16). That includes, without limitation:
  - damage to printers, print heads, dampers, pumps, capping stations, cutters, control boards, firmware or other hardware;
  - wasted, spilled or dried ink, film, powder, garments or other materials;
  - head strikes, crashes, clogs, flooding, overheating or fire;
  - lost production, lost profit, lost data, or business interruption;
  - voided manufacturer or dealer warranties and service agreements;
  - injury to people or damage to property.
- **You are responsible for your printer.** You alone decide whether to run OpenDTF on your hardware. Read [Safety](#safety), stay at the printer while it runs, keep a hand near the power switch, and stop immediately if anything sounds, moves or behaves unexpectedly. Don't leave a printer running OpenDTF unattended.
- **Reverse-engineered behavior.** The protocol, motion limits, cutter, pump and maintenance sequences were worked out from observing one printer. Your printer's firmware, board revision, hardware or calibration may differ, and the same commands may then behave differently or unsafely.
- **Things change.** Features, settings, file formats, defaults and the user interface may change, be renamed or be removed in any release without notice. Settings and projects saved by one version may not open in another.
- **Color and output.** Color profiles, ink limits, white layers and print settings are provided as a convenience. Check your output before production runs; you are responsible for the results.
- **Not affiliated.** OpenDTF is not made, endorsed, supported or approved by any printer manufacturer, dealer, print-head maker or RIP vendor. Contacting them for support with OpenDTF installed may not be possible. Product and company names are used only to describe compatibility and remain the property of their owners.
- **Your local laws apply.** Where the law doesn't allow some of these exclusions or limitations, they apply to the fullest extent the law permits.

If you don't accept these terms, don't use OpenDTF.

## Contributing

Bug reports, printer reports and pull requests are welcome. Read [CONTRIBUTING.md](CONTRIBUTING.md) and the [source rules](docs/CLEAN_ROOM.md) first; [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md) covers building, the code layout and the roadmap.

## License

[GNU Affero General Public License v3 or later](LICENSE) (AGPL-3.0-or-later). See [NOTICE](NOTICE). Versions up to and including 1.0.0-rc.26 were released under the Apache License 2.0. As an additional permission under AGPL section 7, OpenDTF may be combined with the Microsoft DirectX Shader Compiler (`dxcompiler.dll`, `dxil.dll`), which the Windows packages include for faster drawing; see [NOTICE](NOTICE). The license's disclaimer of warranty (section 15) and limitation of liability (section 16) apply in full; see also the [Disclaimer](#disclaimer).

OpenDTF is an independent project, not affiliated with or endorsed by Lancelot, B Transfer, Colorbox or any other printer maker, dealer or RIP vendor. It contains no vendor code, firmware or files, and no vendor software was disassembled; [how it was built](docs/CLEAN_ROOM.md) is documented. Product names are used only to describe compatibility and remain the property of their owners.
