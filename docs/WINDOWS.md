# OpenDTF on Windows

For everything else in OpenDTF (layout, editing, white, printing, maintenance), see the **[User guide (PDF)](OpenDTF-User-Guide.pdf)**.

This page covers installing, download warnings, the printer driver, switching to and from Colorbox, updating and uninstalling.

> **Independent, community software: use it at your own risk.** OpenDTF drives real printer hardware through a protocol reverse-engineered for interoperability. It can damage your printer, void its warranty or waste ink and media. It comes with no warranty, and the authors accept no liability for any damage or loss (GNU AGPL v3, sections 15 and 16). Read [Safety](#safety) and the [Disclaimer](#disclaimer) before your first print.

OpenDTF runs on 64-bit **Windows 10 and 11**. You can keep Colorbox installed next to it.

- [Install](#install)
- [Download warnings (Edge and SmartScreen)](#download-warnings-edge-and-smartscreen)
- [The printer driver](#the-printer-driver)
- [Switching between OpenDTF and Colorbox](#switching-between-opendtf-and-colorbox)
- [Update](#update)
- [The window](#the-window)
- [Uninstall](#uninstall)
- [Small laptops (Intel N95, N100 and similar)](#small-laptops-intel-n95-n100-and-similar)
- [Troubleshooting](#troubleshooting)
- [Safety](#safety)
- [Disclaimer](#disclaimer)

## Install

### The easy way: one line in PowerShell (recommended)

1. Open the Start menu, type **PowerShell** and open **Windows PowerShell**.
2. Paste this line and press **Enter**:

   ```powershell
   irm https://github.com/Astryx-Labs/opendtf/releases/latest/download/install.ps1 | iex
   ```

3. Answer the questions:
   - **Do you accept these terms?** Type `y`. It's the [Disclaimer](#disclaimer).
   - **Which printer do you use from this PC?** Press Enter for the **M1630 Pro**, or `2` for the original **M1630** (alpha). Either installs the driver: close Colorbox first and approve the Windows prompt. Type `3` if you only design: no driver, no printer tools.
   - **Open OpenDTF now?** Press Enter.

This way, none of the warnings below appear.

### The regular installer (setup .exe)

Download `OpenDTF-…-windows-x86_64-setup.exe` from the [latest release](https://github.com/Astryx-Labs/opendtf/releases/latest) and open it.
- Leave **I print on a Lancelot M1630 or M1630 Pro from this PC: install its USB driver** on, and choose **M1630 Pro** or **M1630 (alpha)**.
- Untick it if you only design and export files. Turn printer tools on later in **Settings → General → Printer tools**.
- Edge and Windows warn first: see [Download warnings](#download-warnings-edge-and-smartscreen).

### Portable (.zip)

Download `OpenDTF-…-windows-x86_64.zip`, unzip it anywhere and run `OpenDTF.exe`. Install the driver once: plug in the printer, then **Install driver…** in OpenDTF. (From a terminal: `powershell -NoProfile -ExecutionPolicy Bypass -File "<OpenDTF folder>\driver\install-driver.ps1"`. Windows blocks running the script directly.)

## Download warnings (Edge and SmartScreen)

OpenDTF isn't code-signed, so Windows warns. **That doesn't mean anything is wrong with the file.** To check it, compare with the release's `SHA256SUMS.txt`:

```powershell
Get-FileHash .\OpenDTF-1.0.0-windows-x86_64-setup.exe
```

### 1. Edge flags the download

Hover over the download, click **⋯** and choose **Keep**:

| | |
|---|---|
| ![Edge: the download isn't commonly downloaded](screenshots/windows-download-warning.png) | ![The download's menu, with Keep](screenshots/windows-download-keep.png) |

Then click the arrow next to **Delete** and choose **Keep anyway**:

![SmartScreen: Make sure you trust the file, with Keep anyway](screenshots/windows-download-keep-anyway.png)

In Chrome, choose **Keep**.

### 2. "Windows protected your PC" when you open it

1. Click **More info**.
2. Click **Run anyway**.

Windows asks only the first time.

## The printer driver

**A printer uses one USB driver at a time:**

| Driver | Who can print |
|---|---|
| **OpenDTF (WinUSB)**: Microsoft's own USB driver, built into Windows | OpenDTF |
| **Lancelot (CyUSB3)**: installed with Colorbox | Colorbox |

The OpenDTF installer switches the printer to WinUSB. To see the driver in use, open **Settings → Printers → M1630**:

![Settings → Printers → M1630](screenshots/windows-driver.png)

## Switching between OpenDTF and Colorbox

Only needed on a PC that also runs Colorbox. **While the printer is on OpenDTF's driver, Colorbox can't print.** Nothing is uninstalled when you switch. OpenDTF sets up Windows' own WinUSB driver itself (no PowerShell); if it can't, its message says why.

**Close Colorbox before you switch,** or Windows asks you to restart. If it's open, OpenDTF offers **Close Colorbox and install driver…**. Save your Colorbox work first. If it doesn't close, end it (and `C_M1630 Pro_Driver`) in Task Manager and try again.

**To print from Colorbox:**
1. In OpenDTF, open **Settings → Printers → M1630** and click **Switch back to Lancelot**, then approve the Windows prompt.
2. **Printer driver** now reads **Lancelot (CyUSB3)**.
3. Close OpenDTF and open Colorbox.

**To print from OpenDTF again:**
1. Close Colorbox.
2. Open OpenDTF, then **Settings → Printers → M1630 → Use with OpenDTF**, and approve.
3. **Printer driver** reads **OpenDTF (WinUSB)**.

## One USB port for OpenDTF, another for Colorbox (advanced)

Give one USB port OpenDTF's driver and another Lancelot's, then pick the software by moving the cable. Turn it on in **Settings › Printers › M1630 › USB driver › Ports…**:

![Settings › M1630 › USB driver › Ports…](screenshots/usb-ports.png)

- Set **Use for: OpenDTF or Colorbox** per port. **Driver doesn't match** shows **Fix…**.
- On a new port (or a different hub), OpenDTF asks, or uses **When the printer is on a new port**.

**Without opening OpenDTF:** use the Start menu entries **OpenDTF → Switch printer back to Lancelot driver** and **OpenDTF → Install OpenDTF printer driver**.

If switching back says the Lancelot driver isn't installed, reinstall it from Colorbox's `USB_Driver` folder.

## Update

> **On 1.4.0?** Update by hand once: run the PowerShell line again, or install the new setup `.exe` over it.

OpenDTF updates itself. It installs a signed update when you click **Update ready › Restart to install** or quit. It waits while the printer is busy (**Update after printing**) and never changes the driver. Turn it off in **Settings → Updates**. The portable zip shows **Update available**: unzip the new version over the old one.

Settings live in `%APPDATA%\OpenDTF`.

## The window

The window opens on a connected screen, above the taskbar. On a small screen it opens maximized.

## Uninstall

Go to **Settings → Apps → Installed apps → OpenDTF → Uninstall**, or **Start menu → OpenDTF → Uninstall OpenDTF**. Your settings stay.

If OpenDTF's driver is installed, it asks **Switch the printer back to the Lancelot driver so Colorbox can use it?**
- **Yes** (the default): Colorbox can print again.
- **No**: Colorbox can't print until you switch back: reinstall OpenDTF and use **Switch back to Lancelot (Colorbox)**, or run `powershell -NoProfile -ExecutionPolicy Bypass -File "<OpenDTF folder>\driver\restore-vendor-driver.ps1"` from the OpenDTF Windows zip.

Portable zip: switch back first (**Switch back to Lancelot (Colorbox)** in OpenDTF, or `powershell -NoProfile -ExecutionPolicy Bypass -File "<OpenDTF folder>\driver\restore-vendor-driver.ps1"`), then delete the folder.

## Small laptops (Intel N95, N100 and similar)

| | Minimum | Recommended |
|---|---|---|
| Processor | 4 cores (Intel N95, N100) | 6 cores or more |
| Memory | 8 GB | 16 GB |
| Graphics | DirectX 12 | Iris Xe, AMD or NVIDIA |

If it feels slow:
1. **Plug it in** and set **Settings → System → Power & battery → Power mode → Best performance**.
2. **Update the Intel graphics driver** from [Intel's driver page](https://www.intel.com/content/www/us/en/support/detect.html).
3. **Close other programs,** especially Colorbox and browsers.
4. **Use artwork at print size.** 300 dpi is plenty.

## Troubleshooting

| What you see | What to do |
|---|---|
| **"uses another driver?"**, printer not found, or the installer says it didn't switch | Close Colorbox, then **Settings → Printers → M1630 → Use with OpenDTF**. |
| **"Windows didn't get permission; nothing changed"** | Click the button again and choose **Yes**. |
| **"Couldn't switch the printer driver (code N)"** | Send us **Help › Export support bundle…**. |
| **Windows asks to restart after a switch** | Restart to finish. Close Colorbox before switching next time. |
| **The driver line doesn't change** | Click **Check again**, or replug the USB cable. |
| **OpenDTF feels sluggish** | See [Small laptops](#small-laptops-intel-n95-n100-and-similar). |
| **Something else** | [Open an issue](https://github.com/Astryx-Labs/opendtf/issues) with a screenshot and your Windows version. |

## Safety

OpenDTF moves real hardware: the carriage, the capping station, the ink pump, the film feed and the cutter.
- **Stay at the printer while it runs,** especially the first time. Keep the cover closed and a hand near the power switch.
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
- **Windows drivers.** OpenDTF's installer and its driver switch change which USB driver Windows uses for the printer (Windows' own WinUSB). You make that change at your own risk; switch back to the Lancelot driver to use Colorbox.
- **Not affiliated.** OpenDTF is not made, endorsed, supported or approved by any printer manufacturer, dealer, print-head maker or RIP vendor. Contacting them for support with OpenDTF installed may not be possible. Product and company names are used only to describe compatibility and remain the property of their owners.
- **Your local laws apply.** Where the law doesn't allow some of these exclusions or limitations, they apply to the fullest extent the law permits.

If you don't accept these terms, don't use OpenDTF.
