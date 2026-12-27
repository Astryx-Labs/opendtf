# OpenDTF

[![CI and release](https://github.com/Astryx-Labs/opendtf/actions/workflows/pipeline.yml/badge.svg?branch=main)](https://github.com/Astryx-Labs/opendtf/actions/workflows/pipeline.yml)
[![Latest release](https://img.shields.io/github/v/release/Astryx-Labs/opendtf?include_prereleases&sort=semver&label=release)](https://github.com/Astryx-Labs/opendtf/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/Astryx-Labs/opendtf/total?label=downloads)](https://github.com/Astryx-Labs/opendtf/releases)
[![License: AGPL v3](https://img.shields.io/badge/license-AGPL%20v3-blue)](LICENSE)
![Platforms: macOS, Windows, Linux](https://img.shields.io/badge/platforms-macOS%20%7C%20Windows%20%7C%20Linux-informational)
![Built with Rust](https://img.shields.io/badge/built%20with-Rust-orange?logo=rust)
[![Last commit](https://img.shields.io/github/last-commit/Astryx-Labs/opendtf)](https://github.com/Astryx-Labs/opendtf/commits/main)

**DTF artwork prep for any printer, and a complete RIP for the Lancelot M1630 Pro.**

Free and open source on macOS, Windows and Linux. Knock out, halftone and nest your designs, then export print-ready files and gang sheets for any DTF printer or transfer vendor, or print directly to a Lancelot M1630 Pro.

OpenDTF is an independent project, not affiliated with Lancelot or Colorbox. The printer support is an independent implementation, reverse-engineered for interoperability, with no vendor code or files ([how](docs/CLEAN_ROOM.md)).

**[Download for macOS](https://github.com/Astryx-Labs/opendtf/releases/latest)** · **[Download for Windows](https://github.com/Astryx-Labs/opendtf/releases/latest)** · **[Download for Linux](https://github.com/Astryx-Labs/opendtf/releases/latest)** · **[User guide (PDF)](docs/OpenDTF-User-Guide.pdf)**

![OpenDTF: lay out artwork on the roll, with a live print preview and ink use](docs/screenshots/workspace.png)

## Why OpenDTF

- **Use the computer you already have.** A native app for Mac (Apple silicon and Intel, signed by Apple), Windows 10 and 11, and Linux. Run your shop from a MacBook, or move to Linux, and keep your printer.
- **Plug in and print.** OpenDTF starts the printer itself, with no USB captures, no extra driver programs and no setup files. On Windows, the installer sets up the printer's USB driver for you.
- **Prints straight from your Mac or Linux PC.** OpenDTF has its own USB driver for the M1630 Pro, so no Windows PC and no vendor software are needed. Other RIPs for the M1630 Pro still hand the job to the printer's Windows software.
- **No length limits.** Print a gang sheet as long as your roll. OpenDTF streams each print to the printer as it goes, so there's no job file to fill your disk and no size cap.
- **One app instead of two.** Colorbox splits the work between a RIP and a separate driver program. OpenDTF lays out, RIPs and drives the printer in one window, and streams each print straight to the printer without filling your disk with job files.
- **Export for any DTF printer or transfer vendor.** File › Export… saves a design or a whole gang sheet as PNG or TIFF, RGB (sRGB) on a transparent background at 300 dpi (or 150 / 600), with halftones and knockouts baked in exactly as they print. Gang sheets are re-nested for the vendor's width (13, 22, 24 in or custom) without touching your print sheet, and a vendor check, general guidance drawn from common DTF vendor artwork requirements, flags low resolution, ghost pixels, white boxes, hairlines and spacing first. Editing, export, customer proofs and pricing work with no printer connected or set up, on macOS, Windows and Linux: OpenDTF drives the Lancelot M1630 Pro directly, and any printer on this computer can print sheets through its own printer driver. Other DTF printers get a file.
- **No printer needed for design and export.** Install OpenDTF without the printer driver and turn the printer tools off (the first launch asks; Settings › General › Printer tools or View › Show printer tools later): no printer menus or status, and OpenDTF never connects to a printer. Knockouts, halftones, nesting, export, proofs and pricing all stay.
- **Customer proofs and quotes.** File › Customer proof… makes a one-page PDF, JPG or PNG to send for approval: the design on a shirt in the customer's color at its real size (full front, left chest or back), with its print size, your price and an approval line. Settings › Costs & pricing holds your prices (per square inch, markup on cost or per inch of film, a minimum, rounding and quantity discounts), and the status bar's estimate then shows what the sheet sells for, the profit before labor, and a quote to copy.
- **Shirt sizes in one click.** Select a design and pick a size under Shirt size in the options bar: it's fitted inside that size's largest print area, proportions kept, with a preview on the sheet first. For an order, One copy per size… adds one copy of the design per size ("tiger · Adult L") and auto-nests the sheet. Adult and Youth sizes are built in; Settings › Media & layout › Shirt sizes holds your own blanks and groups (Toddler, Hoodie, Tote…).
- **Halftones and knockouts for softer, lighter prints.** Turn solid areas into halftone dots, knock out the garment color, and halftone the white underbase under large designs, so prints feel softer, breathe better and use less ink. Preview it all live on the shirt color.
- **A modern RIP.** Non-destructive image editing, background removal that clears several areas in one cutout (each with its own color and tolerance), gang sheets with shape-aware nesting, and a live preview of every ink channel, built in.
- **Scheduled maintenance.** A head clean, a nozzle check and a film feed on their own at set times, every few hours or after the printer sits idle, even overnight, so the head stays healthy on days you don't print. Runs only when the printer is idle, gives a 60-second heads-up you can skip, always ends capped, and keeps a 90-day maintenance history. Settings › Printers › Maintenance. Thanks to Ben for the idea. For a routine on demand, **Printer menu › Full maintenance** runs two head cleanings, a nozzle check and a 50 mm feed in one go, and every start-up now stirs and circulates the white ink once. OpenDTF can offer Full maintenance on the day's first connect, keeps the computer awake for a scheduled run (and warns on battery), and tracks the **waste ink bottle**, learning from your emptyings how fast your printer fills it. Help › Printable care checklist prints a one-page routine to keep by the printer.
- **A USB port for each program (Windows, advanced).** On a PC that also runs Colorbox, give one USB port OpenDTF's driver and another Colorbox's, then choose the software by moving the cable: no driver switching, and it survives restarts. Settings › Printers › M1630 › USB driver › Ports… lists every port the printer has used, asks about new ones and tells you if Windows changes one.
- **Know your costs before you print.** Ink, film, time and cost for every print, plus preflight checks that catch low-resolution art and ghost pixels (semi-transparent edges that print as a speckled white halo).
- **Stays up to date by itself.** New stable releases download in the background and install when you restart or quit OpenDTF, never while the printer is printing, cleaning or moving, or while the queue has jobs. Every update is checked against the OpenDTF project's signature first, and nothing unsigned is installed. Turn it off in Settings › Updates.
  **Windows, 1.4.0:** automatic updates didn't install on Windows in 1.4.0 (a bug, fixed in 1.5). Windows installs on 1.4.0 must install 1.5 by hand once, with the one-line installer or the setup program; from 1.5 on, updates are automatic. macOS and Linux AppImage updates worked in 1.4.0.
- **Built in Rust.** Fast, memory-safe and native, with no runtime to install. The source is open under the GNU AGPL v3, so anyone can check it, fix it and improve it, and any version that is shared, or offered to others over a network, has to stay open too.

## OpenDTF, Colorbox and NXRIP

Colorbox Pro v1.2 is the RIP and driver bundle that ships with the M1630 Pro. NXRIP is a newer DTF RIP for Windows and Apple-silicon Macs. For the M1630 Pro, it prepares the print file, and the printer's own Windows control software prints it.

| | Colorbox Pro v1.2 | NXRIP 2.0 (Windows), 0.1.8 (Mac), public test | OpenDTF |
|---|:---:|:---:|:---:|
| **macOS** | — | Apple silicon | ✓ Apple silicon and Intel |
| **Linux** | — | — | ✓ |
| **Windows** | ✓ | ✓ | ✓ |
| **Prints to the M1630 Pro directly from Mac or Linux** | — | — (file output; prints through the printer's Windows software) | ✓ (own USB driver) |
| RIP and printer control in one app | — (RIP plus a separate driver program) | — (not for the M1630 Pro) | ✓ |
| Open source, free for good | — (comes with the Lancelot printer) | — (free during public testing) | ✓ (AGPL v3) |
| 720 × 1440 dpi weave, CMYK + white | ✓ | ✓ | ✓ |
| White modes: under color, fill, gradient ±, spot channel, inverse | ✓ | ? | ✓ |
| White ink volume: normal or double | ✓ | ? | ✓ |
| Choke and spread (white inflation) | ✓ | ? (Epson only) | ✓ (with a one-strip choke test print) |
| Feathering | ✓ | — (Hoson only, not the M1630 Pro) | ✓ (Standard and Fine) |
| Bidirectional or unidirectional printing | ✓ | — (Hoson only, not the M1630 Pro) | ✓ |
| Automatic and manual film cutter | ✓ | — (not for the M1630 Pro) | ✓ |
| Printer color profiles (`.pmm`) with the ISO Coated v2 reference | ✓ | — (its own color settings) | ✓ |
| Accurate color with no profile files (built-in M1630 profile) | — | ? | ✓ |
| Per-channel ink volume, mirror | ✓ | ? | ✓ |
| Nozzle check, head cleaning, power ink flush, load ink, film feed, carriage jog | ✓ | — (not for the M1630 Pro) | ✓ |
| Head cleaning during long prints, between passes, in register | ✓ (every 800 passes) | — (not for the M1630 Pro) | ✓ (every N passes like Colorbox, at safe points, or on request) |
| The printer's front-panel buttons | ✓ | — (not for the M1630 Pro) | ✓ |
| Contour (true-shape) nesting | ? | ✓ | ✓ |
| Upscaling for low-resolution art | ? | ✓ (AI) | ✓ |
| Background removal | ? | ✓ (AI, on the computer or in NXRIP Cloud; eyedropper color) | ✓ (color, several areas per design, magic wand, edges) |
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
| Job queue (reorder, pause before each job, stops safely on errors) | ? | — (Hoson only, not the M1630 Pro) | ✓ |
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
| Print speed (Low / Medium / High) | ✓ | — (Hoson only, not the M1630 Pro) | ✓ (both directions) |
| Printer start-up, measured on the same printer: from power-on / printer already on | ≈ 66 s / ≈ 11 s | — (not for the M1630 Pro) | ≈ 64 s / ≈ 10 s (waits for the printer's own ready signal) |
| White ink stirring and circulation timing | — (fixed in a config file) | — (not for the M1630 Pro) | ✓ (Settings › Maintenance) |
| Two-way alignment per speed | ✓ (factory-mode calibration) | — (not for the M1630 Pro) | ✓ (in Settings, Medium aligned out of the box) |
| Waste ink bottle estimate | ? | ? | ✓ (learns how fast your printer fills it; warns, and schedules wait) |
| Updates itself | ? | ? | ✓ (signed releases, installs on restart or quit, never while printing; Windows from 1.5) |

✓ offered · — not offered · ? not listed by the vendor. NXRIP details are from [nxrip.com](https://nxrip.com/) (2.0 for Windows and 0.1.8 for Mac, public testing, checked December 21, 2026) and compare what it does for the M1630 Pro, which it supports through file output only; its direct printer controls are for Hoson printers; Colorbox details are from its manual and settings. Corrections are welcome.

## Artwork prep compared

How OpenDTF's artwork tools compare with popular halftone and knockout software. Each column comes from the product's own pages, as of December 2026. "?" means the product's pages don't say.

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
- Crop, rotate and flip; background removal by color, magic wand or edges. Shift-click adds another area: each clears its own color at its own tolerance, connected or everywhere, and together they make one cutout (a backdrop and a shadowed floor, say). Numbered pins on the artwork move an area.
- Levels, curves over a histogram, exposure, contrast, saturation and vibrance; color replace; sharpen and denoise.
- Upscaling for low-resolution art.
- Freeform size: unlock the proportions (the link between W and H, or Shift while dragging a corner) and size any artwork to an exact width × height, like 8 in × 2 in.

**Text**
- Every font installed on your computer, with search and recently used fonts.
- Size text to exactly what you need: stretch the text box with its corner handles, or type W × H (for example 8 in × 2 in), and the letters fill it.
- Letter and line spacing, and an outline around the letters in any color.
- Text is redrawn from the font's outlines at print resolution for its size and proportions, so it stays sharp when enlarged or stretched.
- Opens PNG, JPEG, TIFF, WebP, GIF, HEIC, SVG and PDF; SVG and PDF stay sharp at any size.
- One-click ghost pixel removal, so soft shadows and glows don't print as a speckled white halo.

**Halftones and knockouts**
- One Halftone & knockout panel: pick the shirt (it is also the garment preview), then Solid, Halftone, Knockout or Both, with one screen shared by the halftone and the knockout's fade.
- Black, white and color knockouts: the parts of the design that match the shirt are removed and fade out through halftone dots, so the shirt shows through and the white underbase follows the dots. Pick the shirt color on the artwork.
- Artistic halftones in eight dot shapes: round, ellipse, diamond, square, line, cross, grid and FM, with lines per inch and angle.
- Fade curve: black point, gamma and white point map the artwork's tone to dot size before screening, with Soft fade, Linear, Punchy and Vintage presets.
- LPI test sheet (Printer › Print LPI test sheet…): an 11 × 4 in strip of 15–65 lpi patches to find the finest screen your film and press hold; OpenDTF remembers it and warns when a design's screen is finer.
- Live and non-destructive: every setting updates as you drag, and Reset brings the artwork back.
- Halftoned white underbase: under solid color only part of the area gets white, as dots (coverage, screen, frequency and angle, with a solid rim so outlines stay crisp), for lighter, softer large prints that use less white ink. The ink and cost estimates follow.
- Preview on the garment: one garment-color control (film, black, white, gray, navy, any color from the picker or the sheet, and your last custom color) shared by the preview, the knockout and customer proofs.

**Gang sheets**
- Batch import: folders, ZIP files and multipage PDFs, with quantities read from file names like 'Logo 6 copies.png'. The new items land laid out below the sheet, ready to print.
- Multi-select, align and distribute, copies, and step and repeat.
- Snapping and smart guides, and a sheet grid shown by default (View › Show Grid; snapping to the grid is its own switch, off at first).
- Shirt size presets: fit the selection inside a size's largest print area (Adult S–4X and Youth XS–XL built in, your own sizes and groups in Settings › Media & layout › Shirt sizes, in inches or mm), previewed as a dashed box on the sheet; One copy per size… adds a named copy per size of an order, then auto-nests, in one undo step.
- Auto-nest by bounding box or by the artwork's actual shape, with rotation, to save film.

**Export for other printers and vendors**
- File › Export… (⌘E, or right-click a design): the selected design at its size, every selected design as its own file, or the whole sheet as one gang sheet.
- PNG or TIFF (LZW), RGB (sRGB) on a transparent background, 300, 150 or 600 dpi embedded in the file; every pixel solid or clear, halftones and knockouts baked in as OpenDTF prints them. The receiving RIP adds the white underbase.
- Gang sheets nested for 13, 22 or 24 in or a custom width with ⅛, ¼ or ½ in spacing, using the shape-aware nesting; the print sheet and its undo history stay as they are.
- A vendor check before you export, drawn from common DTF vendor artwork requirements (not any one vendor's rules): 300 dpi at print size, semi-transparent pixels, white boxes behind designs, hairlines under 0.3 mm, spacing, with one-click fixes.
- Written in the background a strip at a time (big sheets stay light on memory), and saved only once complete.

**Customer proofs and pricing**
- File › Customer proof… (or right-click a design): a one-page PDF (Letter or A4, sharp text), JPG or PNG with your shop name, the date, the design on our own shirt drawing in the customer's color at its real size for a full front, left chest or back, its print size, price and shirt, a note, an approval line, and optionally the halftone dots up close.
- Settings › Costs & pricing: per square inch, markup on cost or per inch of film; a minimum, rounding up to $0.05 / $0.25 / $1.00, three quantity tiers, and the blank and pressing for a finished shirt, with a worked example. Money is counted in whole cents.
- The status bar's estimate adds the sheet's price; click it for the cost, your price, the profit before labor, each design's price, and Copy quote.

**Color and white**
- ICC color management (LittleCMS) with your printer's profile package; finds the ISO Coated v2 reference on its own.
- TIFF spot-white channels ("W1" or "White").

**Production**
- Projects, recent files, autosave and crash recovery, and print presets.
- Ink, film, time and cost estimates, with your own prices.
- Pause, resume and cancel safely mid-print; unlimited roll length.
- A status bar that shows one thing at a time and never cuts off: progress or a scheduled run first, then new messages for 8 seconds (older ones wait under the clock), and notices such as the waste bottle or the queue folded into +N.
- Film forward, carriage ◀ ▶ and Home & cap right on the toolbar: click for a step, hold to keep moving.
- Dark and light themes.
- The window always opens inside the screen's usable area, never under the Windows taskbar, the macOS Dock or a Linux panel, and comes back from a monitor that's been unplugged.
- Printer tools can be turned off for design and export only (the first launch asks, with a box for automatic updates), and on Windows the printer driver switch closes Colorbox for you and reports how it went; uninstalling offers to give the printer back to Colorbox.

## Screenshots

| | |
|---|---|
| ![Curves over the histogram, live on the photo](docs/screenshots/editing.png) | ![White underbase modes](docs/screenshots/white.png) |
| **Editing:** curves, levels, color and detail, non-destructive | **White:** six underbase modes, choke and spread, double white |
| ![Print dialog with ink, film and cost](docs/screenshots/print.png) | ![Shape-aware auto-nest](docs/screenshots/gang-sheet.png) |
| **Print:** passes, time, ink, film and cost before you print | **Gang sheets:** shape-aware auto-nest with rotation |
| ![The printer menu: film and carriage moves, maintenance](docs/screenshots/maintenance.png) | ![Settings: automatic head cleaning, scheduled maintenance and maintenance](docs/screenshots/settings.png) |
| **Printer menu:** film and carriage moves, nozzle check, cleaning, power flush, cut | **Settings:** grouped by task; head cleaning every N passes, like Colorbox, and scheduled maintenance |
| ![Switching the printer between OpenDTF and the Lancelot driver](docs/screenshots/windows-driver.png) | ![The light theme](docs/screenshots/light-theme.png) |
| **Windows driver switch** (only on a PC that also runs Colorbox): move the printer between OpenDTF and Colorbox in one click, or give each its own USB port (Settings › M1630 › USB driver › Ports…) and just move the cable | **Light theme** |

## Printers

OpenDTF drives each printer through a **printer profile**: a short file of values (pump signal and timings, print motion, carriage travel, print start, cutter) checked against safety limits, with a status of Stable, Beta or Alpha. See [docs/PRINTER-PROFILES.md](docs/PRINTER-PROFILES.md) for the format and how to try one; submitting new printers opens soon.

- **Lancelot M1630 Pro** (13" roll, single Epson XP600 head): Stable, fully supported.
- **Lancelot M1630 (original)**: Alpha. It has printed on a real M1630, but print position, Measure… and color still need work. Choose **M1630** when OpenDTF asks which printer it is (or in Settings › Printers › M1630): it then sends the pump signal the original expects, with its own cleaning times and carriage motion (one speed), and leaves the cutter off. Its settings come from a USB capture of the vendor's Wellprint software; measure its carriage travel first (Settings › Printers › Calibration › Measure…). Thanks to Benjamin Freedman for the captures.
- **Sister models:** printers sold under other brands, such as B Transfer's, appear to be the same machine with the same control board, and are likely to work. They haven't been tested yet. If you have one, please [tell us how it goes](https://github.com/Astryx-Labs/opendtf/issues).

## Install

Three steps: install OpenDTF, answer one question on first launch, then plug in the printer. Downloads are on the **[Releases](https://github.com/Astryx-Labs/opendtf/releases/latest)** page.

### 1. Install OpenDTF

**Windows 10 and 11.** Open **PowerShell** (Start menu → type "PowerShell"), paste this line and press Enter:

```powershell
irm https://github.com/Astryx-Labs/opendtf/releases/latest/download/install.ps1 | iex
```

- It downloads OpenDTF, checks it and installs it for you, with no administrator rights needed, a Start menu entry, and an uninstaller in **Settings → Apps**. There's no "Windows protected your PC" warning.
- It asks which printer you use from this PC: **1) M1630 Pro** (the default), **2) M1630** (alpha) or **3) None, I only design**. Either printer installs its USB driver (the same one; Windows asks for permission once) and starts OpenDTF set to that printer. **3** installs OpenDTF for design and export only.
- Prefer a regular installer? Download `OpenDTF-…-windows-x86_64-setup.exe` from the release. Its checkbox "I print on a Lancelot M1630 or M1630 Pro from this PC: install its USB driver" is on by default, with **M1630 Pro** or **M1630 (alpha)** under it. It isn't code-signed, so your browser and Windows warn before it runs: see [Windows warnings](docs/WINDOWS.md#download-warnings-edge-and-smartscreen). A portable `.zip` is there too.
- The full Windows guide: **[OpenDTF on Windows](https://opendtf.dev/docs/windows)**. On the small laptops that often come with DTF printers (Intel N95, N100), see [tips for small laptops](https://opendtf.dev/docs/windows#small-laptops-intel-n95-n100-and-similar).

**macOS.** Open the `.dmg` and drag OpenDTF to Applications. It's signed and notarized by Apple, and works on Apple silicon and Intel Macs.

**Linux.** Use the `.AppImage`, the `.deb` (Debian, Ubuntu) or the tarball. The `.deb` and the tarball's `install.sh` set up USB access for the printer.

### 2. First launch

The first time you open OpenDTF, it asks one question:

![Welcome to OpenDTF, with the choices numbered](docs/guide/img/annotated-welcome.jpg)

1. **M1630 Pro:** printing, maintenance, white ink and start-up, plus everything for design and export.
2. **M1630 (alpha):** the original M1630. It has printed on a real M1630, but print position, Measure… and color still need work. The cutter stays off for now.
3. **No printer:** knockouts, halftones, nesting, export, proofs and pricing, with no printer menus or driver.
4. **Keep OpenDTF up to date automatically:** on by default (see [Updates](#updates) below).
5. **Continue.** Choosing a printer also sets its printer profile, so OpenDTF doesn't ask again. You can change all of it later in Settings. The Windows installer answers the first question for you.

### 3. Connect the printer

1. Plug the printer into USB and switch it on.
2. OpenDTF finds it and starts it with its built-in start-up. There are no capture files or setup scripts. The printer runs its own routine first (about a minute); OpenDTF waits for it.
3. The printer button at the top right reads **M1630 Pro ready**. Click it for film and carriage moves and the maintenance steps; the quick moves beside it feed the film, move the carriage and Home & cap.
4. Not an M1630 Pro, or printing the full width? Measure the carriage travel once in **Settings › Printers › Calibration › Measure…**: it walks the carriage out in small checked steps, homes and caps, and sets the printable width for your printer.

![The workspace, with its areas numbered](docs/guide/img/annotated-overview.jpg)

Color works out of the box: OpenDTF has a **built-in M1630 Pro profile**, fitted to the printer's own profile package (on average about 1 ΔE2000 from it), and a **built-in M1630 profile** for the original M1630, fitted to its Colorbox profile ([details](tools/color/BUILTIN_PROFILE.md)). OpenDTF never loads a profile on its own. If you have the package (`.pmm`) from the printer's software, or another printer profile (`.icc`), you can load it under **Color → Printer → Load…** to use it exactly.

OpenDTF is tested on our own M1630 Pro, but it drives real hardware, so read [Safety](#safety) and the [Disclaimer](#disclaimer) before your first print.

### Windows: Colorbox on the same PC

Only needed on a Windows PC that also runs Colorbox, usually the Lancelot laptop that ships with the printer. A printer has one USB driver at a time: OpenDTF's or Colorbox's. Keep Colorbox installed and switch either way any time in **Settings → Printers → M1630** ([screenshot](docs/screenshots/windows-driver.png)). Close Colorbox before you switch, or Windows asks for a restart.

Switching often? Turn on **USB ports** (advanced, from 1.7) and give one USB port to OpenDTF and another to Colorbox: then you just move the cable. More in [OpenDTF on Windows](https://opendtf.dev/docs/windows#switching-between-opendtf-and-colorbox).

### Updates

OpenDTF checks GitHub once a day for a newer version, and sends nothing else. With **Install updates automatically** on (the default):
- a new stable release downloads in the background;
- its signature is checked against the OpenDTF project's key;
- it installs when you restart or quit OpenDTF, never while the printer is busy or the queue has jobs.

Release candidates are offered only if you installed one. On Linux, the AppImage updates itself; `.deb` and tarball installs show a notice instead. Turn either off in **Settings → Updates**, or check any time with **Help → Check for Updates…**.

OpenDTF is tested on the printer from macOS; the Windows and Linux packages are newer, so please [report](https://github.com/Astryx-Labs/opendtf/issues) how they work for you. To build from source, see [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md).

## Safety

OpenDTF moves real hardware: the carriage, the capping station, the ink pump, the film feed and the cutter.
- **Stay at the printer while it runs,** especially the first time. Keep the cover closed and a hand near the power switch.
- OpenDTF computes every move from the printer's live position, within its calibrated travel, switches the pump off on every exit, and never writes to the printer's flash memory.
- If anything sounds, moves or looks wrong, switch the printer off.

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
