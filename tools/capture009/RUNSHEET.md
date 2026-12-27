# Capture 009 run sheet: feather, print direction, cutter

**Goal:** record how these Colorbox settings change what is sent to the printer, so OpenDTF can match them:
- Feather Size
- Print Direction
- Manual Cutter
- Automatic Cutter

Speed (Low / Medium / High) and Power ink Flushing come in a later capture. Clean room: we record only the USB traffic and what the screens show. Nothing from the vendor's software goes into the repository.

## Before you start
- **Capture setup:** the same as captures 005–008.
  - USBPcap with full payload, saved to `captures/009/usb-009-<time>.pcap`.
  - The control-channel taps (21005 and 9100), saved to `captures/009/`.
  - **Leave the capture running while you change settings,** so the taps also record each setting change.
- **Film:** about 250 mm loaded.
- **Images:** the shared `capture009-images` folder (`job-A.png` … `job-I.png`).
  - Every job uses its own file. Colorbox reuses a cached job when the image is the same (capture 007), and we need a fresh RIP each time.
  - All the files contain the same 10 mm KCMYRGW patches.
- **Placement:** each image at **X = 0, Y = 0**. X Margin stays 105.00 and Speed stays **High**.
- **Settings for every job unless the job says otherwise:**
  - White ink setting "100 % White under any colored pixel"
  - Normal white volume
  - Ink volume all 0
  - Feather 70
  - Bidirection
  - Both cutters off
- **Change only one setting per job.** Write down the clock time when you change a setting and when you press Print, and wait until the printer is idle before the next step.

## Jobs, in this order

| # | Image | Change before printing | Afterwards |
|---|---|---|---|
| **1** | job-A.png | none: Feather **70** (the default) | |
| **2** | job-C.png | Feather Size **100** | Set feather back to **70** |
| **3** | job-D.png | Print Direction → **Unidirection** | |
| **4** | job-B.png | Print Direction → **Bidirection** | |
| **5** | job-H.png | Cutter Setting → Manual Cutter → **On** | Manual Cutter → **Off** |
| **6** | job-I.png | Cutter Setting → Automatic Cutter → **On** | Automatic Cutter → **Off** |

**Cutter submenus:** if a cutter submenu has more options than On/Off (a length, a delay, a count), photograph it before you change anything and note the value you used.

## Write down for each job
- The clock times: setting changed, Print pressed, printer idle.
- Anything odd: extra cleaning, panel messages, the cutter's movement, a different sound or speed.

## Then
Stop the capture. Plug the printer back into the Mac. I'll decode it into `CAPTURE009.md`, with every claim checked by a verify script, before any of it changes the driver.
