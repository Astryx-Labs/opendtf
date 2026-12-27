# OpenDTF on Windows

For everything else in OpenDTF (layout, editing, white, printing, maintenance), see the **[User guide (PDF)](OpenDTF-User-Guide.pdf)**.

Everything Windows users need: installing, the download warnings, the printer driver, switching between OpenDTF and Colorbox, updating and uninstalling.

> **Independent, community software: use it at your own risk.** OpenDTF drives real printer hardware through a protocol reverse-engineered for interoperability. It can damage your printer, void its warranty or waste ink and media. It comes with no warranty, and the authors accept no liability for any damage or loss (GNU AGPL v3, sections 15 and 16). Read [Safety](#safety) and the [Disclaimer](#disclaimer) before your first print.

OpenDTF runs on 64-bit **Windows 10 and 11**. You can keep Colorbox installed next to it: OpenDTF needs about 70 MB.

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
   - **Which printer do you use from this PC?** Press Enter (or type `1`) for the **M1630 Pro**, or `2` for the original **M1630** (beta): either installs the printer's driver (the same one), Windows asks for administrator rights once, and OpenDTF starts set to that printer. Type `3` if you only design and export files: no driver is installed and OpenDTF starts with its printer tools off. If Colorbox is open, close it first (see [Switching](#switching-between-opendtf-and-colorbox)).
   - **Open OpenDTF now?** Press Enter.

What it does:
- downloads OpenDTF and checks it against the release's checksums;
- installs it for your user account, with no administrator rights needed, in `%LOCALAPPDATA%\Programs\OpenDTF`;
- adds Start menu entries and an entry in **Settings → Apps** so you can uninstall it.

Because PowerShell downloads the files itself, **none of the warnings below appear.**

### The regular installer (setup .exe)

Download `OpenDTF-…-windows-x86_64-setup.exe` from the [latest release](https://github.com/Astryx-Labs/opendtf/releases/latest) and open it.
- It installs for all users in `Program Files`, so it asks for administrator rights.
- It includes the printer driver as a checkbox, on by default: **I print on a Lancelot M1630 or M1630 Pro from this PC: install its USB driver**, with **M1630 Pro** (the default) or **M1630 (beta)** under it, so OpenDTF starts set to that printer. If you only design and export files for another printer or a transfer vendor, untick it: no driver is installed, and OpenDTF starts with its printer tools off (no printer menus, and it never connects to a printer) without asking. You can turn them on later in **Settings → Printer tools**. Updating over an installed OpenDTF never changes that setting.
- It isn't code-signed, so Edge and Windows warn first: see [Download warnings](#download-warnings-edge-and-smartscreen).

### Portable (.zip)

Download `OpenDTF-…-windows-x86_64.zip`, unzip it anywhere and run `OpenDTF.exe`. Set up the printer driver once with `driver\install-driver.ps1` (right-click → **Run with PowerShell**).

## Download warnings (Edge and SmartScreen)

OpenDTF is free and isn't code-signed, because a code-signing certificate is a yearly paid subscription. Microsoft Defender SmartScreen warns about any program that is new and unsigned. **The warnings don't mean anything is wrong with the file.** To check a download yourself, compare it with the release's `SHA256SUMS.txt`:

```powershell
Get-FileHash .\OpenDTF-1.0.0-windows-x86_64-setup.exe
```

The PowerShell install above skips all of these warnings.

### 1. Edge flags the download

Edge shows that the file "isn't commonly downloaded". Hover over the download, click **⋯** and choose **Keep**:

| | |
|---|---|
| ![Edge: the download isn't commonly downloaded](screenshots/windows-download-warning.png) | ![The download's menu, with Keep](screenshots/windows-download-keep.png) |

SmartScreen asks once more. Click the arrow next to **Delete** and choose **Keep anyway**:

![SmartScreen: Make sure you trust the file, with Keep anyway](screenshots/windows-download-keep-anyway.png)

Chrome shows a similar warning in its download bar: choose **Keep**.

### 2. "Windows protected your PC" when you open it

The first time you open the installer, Windows shows a blue **Windows protected your PC** screen with only a **Don't run** button.
1. Click **More info**. The publisher shows as "Unknown publisher".
2. Click **Run anyway**.

Windows asks only the first time.

## The printer driver

On Windows, a program needs a USB driver to talk to the printer, and **a printer has one driver at a time**:

| Driver | Who can print |
|---|---|
| **OpenDTF (WinUSB)**: WinUSB is Microsoft's own USB driver, built into Windows | OpenDTF |
| **Lancelot (CyUSB3)**: installed with Colorbox | Colorbox |

The OpenDTF installer switches the printer to WinUSB. It uses [libwdi](https://github.com/pbatard/libwdi), the same tool as Zadig.
- With the printer plugged in, the switch happens right away.
- Without it, Windows uses the driver when you plug the printer in.

To see which driver the printer uses now, open **OpenDTF → Preferences → Printer → Connection**:

![Preferences → Printer → Connection](screenshots/windows-driver.png)

## Switching between OpenDTF and Colorbox

**Do you need this?** Only on a Windows PC that also runs Colorbox, which is usually the Lancelot laptop that ships with the printer. On a Windows PC without Colorbox, on a Mac and on Linux, OpenDTF's installer sets up the printer once and you never switch.

You can switch either way at any time, and nothing is uninstalled.

**Close Colorbox before you switch.** While Colorbox holds the printer, Windows can't change the driver right away and asks you to restart the PC to finish. OpenDTF lets go of the printer itself when you switch, and checks for Colorbox (and its `C_M1630 Pro_Driver` helper) before Windows asks for permission. If Colorbox is open, OpenDTF says **Colorbox is open and holding the printer** and offers **Close Colorbox and install driver…**: it asks you to confirm, closes Colorbox the way clicking X does, stops its driver helper, and only then switches the driver. Save your work in Colorbox first. If Colorbox doesn't close, nothing is changed: close it yourself (and `C_M1630 Pro_Driver` in Task Manager › Details) and try again.

**With the printer unplugged,** **Settings › Printer tools › Install driver…** installs OpenDTF's driver for later. The page then reads **the printer driver is installed. It's used when you plug in and switch on the printer.** If the printer shows up on the Lancelot driver after all, the page offers the switch again.

**To print from Colorbox:**
1. In OpenDTF, open **Preferences → Printer → Connection** and click **Switch back to Lancelot**, then approve the Windows prompt.
2. **Printer driver** now reads **Lancelot (CyUSB3)**.
3. Close OpenDTF and open Colorbox.

**To print from OpenDTF again:**
1. Close Colorbox.
2. Open OpenDTF, then **Preferences → Printer → Connection → Use with OpenDTF**, and approve.
3. **Printer driver** reads **OpenDTF (WinUSB)**.

## One USB port for OpenDTF, another for Colorbox (advanced)

The M1630 Pro has no USB serial number, so Windows keeps a **separate driver for each USB port** the printer has been plugged into. You can use that: give one port OpenDTF's driver and another Lancelot's, and then choose the software by moving the cable, with no switching. It survives unplugging and restarting the PC.

Turn it on in **Settings › Printer › Connection › USB ports** (from 1.7, off by default):

![Settings › Connection › USB ports](screenshots/usb-ports.png)

- **Every port the printer has used is listed**, with its driver now, whether the printer is there now, and a status: **Ready for OpenDTF / Colorbox**, **Driver doesn't match** (with **Fix…**), or **Set when plugged in here**.
- **Use for: OpenDTF or Colorbox.** With the printer in that port, OpenDTF switches **that port only** (Windows asks for permission); the printer's other ports keep their drivers. For a port the printer isn't in, the choice is saved and applied the next time it's plugged in there.
- **A new port** (one the printer has never used, including any port on a USB hub): OpenDTF asks which program it's for, or uses your choice under **When the printer is on a new port**. Windows usually gives a new port Lancelot's driver.
- **If Windows changes a port's driver** (an update, or another driver install), OpenDTF says so and the port shows **Fix…**.
- A Colorbox port needs Lancelot's driver installed on the PC (Colorbox installs it); OpenDTF doesn't include it.

With the setting off, the switch above works as before: one driver for the printer, whichever port it's in.

Ports are told apart by their place on the PC (the USB controller, the hub and the socket), so the same socket on a different USB hub, or a different hub, counts as a new port.

**Without opening OpenDTF:** use the Start menu entries **OpenDTF → Switch printer back to Lancelot driver** and **OpenDTF → Install OpenDTF printer driver**.

If switching back says the Lancelot driver isn't installed, reinstall it from Colorbox's `USB_Driver` folder.

## Update

> **On 1.4.0?** Automatic updates didn't install on Windows in 1.4.0 (a bug, fixed in 1.5): **Restart to install** closed OpenDTF, but the update didn't run. Windows installs on 1.4.0 must install 1.5 by hand once: run the PowerShell line again, or install the new setup `.exe` over the old one. Your settings are kept. From 1.5 on, updates are automatic.

OpenDTF updates itself. It asks GitHub once a day whether a newer stable version is out, downloads it in the background, checks it against the OpenDTF project's signature (nothing unsigned is ever installed), and installs it when you **restart** (the status bar's **Update ready › Restart to install**) or the next time you **quit**. Turn it off in **Preferences → Updates → Install updates automatically**, or turn off **Check for updates** so OpenDTF never contacts GitHub; **Help → Check for Updates…** still checks by hand.

- **Setup `.exe` installs:** the new installer runs on its own after OpenDTF quits, and Windows asks for permission, as for any install.
- **PowerShell (`install.ps1`) installs:** they update the same way, without asking.
- **Portable zip:** shows **Update available** with the download link instead; unzip the new version over the old one.
- **Never while printing:** an update waits while the printer is printing, cleaning or moving, or while the queue has jobs (**Update after printing**).
- An update never changes the printer's driver.

To update by hand at any time, run the same PowerShell line again (it replaces the app and keeps your settings), or install the new setup `.exe` over the old one.

Your settings live in `%APPDATA%\OpenDTF`. The version you run is shown in **Help → About**.

## The window

OpenDTF's window opens inside the screen's usable area, never under the taskbar (on any edge), and a window left on a monitor that's no longer connected comes back onto one you have. On a small screen (below 1024 × 640 points at your display scaling) it opens maximized.

## Uninstall

Go to **Settings → Apps → Installed apps → OpenDTF → Uninstall**, or use **Start menu → OpenDTF → Uninstall OpenDTF**.
- Your settings (`%APPDATA%\OpenDTF`) stay.
- **If OpenDTF's printer driver is installed, the uninstaller asks: Switch the printer back to the Lancelot driver so Colorbox can use it?** Yes is the default (and what a silent uninstall does). Yes removes OpenDTF's driver and Windows gives the printer back to the Lancelot driver, so Colorbox can print again. It asks for administrator rights once if you installed with PowerShell; the setup `.exe` already has them. Colorbox can stay open.
  - **Printer unplugged:** OpenDTF's driver is removed, and the next time you plug in the printer, Windows sets it up on the Lancelot driver, if that driver is installed. If it isn't, reinstall it from Colorbox's `USB_Driver` folder.
  - **No:** the printer keeps OpenDTF's driver, and Colorbox can't print until you switch back. Reinstall OpenDTF and use **Preferences → Printer → Connection → Switch back to Lancelot**, or run `driver\restore-vendor-driver.ps1` from the OpenDTF Windows zip.
  - Only OpenDTF's own driver is ever removed, never the Lancelot driver. Each switch back is logged in `%ProgramData%\OpenDTF\restore-vendor-driver.log`.
- Updating never asks this and never changes the printer's driver: an update installs over OpenDTF instead of uninstalling it.
- The portable zip has no uninstaller: run `driver\restore-vendor-driver.ps1` first if you want the printer back on the Lancelot driver, then delete the folder.

## Small laptops (Intel N95, N100 and similar)

OpenDTF runs smoothly on the small laptops that often come with DTF printers, including the Intel N95 laptop that ships with the Lancelot M1630 Pro. Since rc.21, OpenDTF prepares prints on all four cores and adds artwork in the background. These processors are still slower than a modern Mac or PC, so very large sheets take longer to prepare. The tips below help if it ever feels slow.

**What to expect**

| | Minimum | Recommended |
|---|---|---|
| Processor | 4 cores (Intel N95, N100) | 6 cores or more (Core i5, Ryzen 5 or newer) |
| Memory | 8 GB | 16 GB |
| Graphics | DirectX 12 (any Intel UHD or newer) | Intel Iris Xe, or any AMD or NVIDIA graphics |

On a 4-core laptop, expect live edits on big artwork to lag a moment: curves, levels, halftones, upscaling and white previews. Layout and printing work at normal speed.

**Free fixes that help the most**

1. **Plug it in, and set Windows to best performance.** On battery, these chips slow themselves down a lot. Go to **Settings → System → Power & battery → Power mode → Best performance**.
2. **Update the Intel graphics driver.** Laptops often ship with a driver that is years old. Get the newest one from [Intel's driver page](https://www.intel.com/content/www/us/en/support/detect.html) (Intel Driver & Support Assistant), or from Windows Update → Advanced options → Optional updates.
3. **Close other programs,** especially Colorbox and web browsers. With 8 GB of memory, Windows starts swapping to disk when memory runs short, and everything slows down.
4. **Use artwork at print size.** A 300 dpi image for a 12-inch print is plenty; much larger files only slow editing down. OpenDTF's Preflight flags artwork that is too small, not too big.
5. **Turn off Windows' visual effects** if the whole PC feels slow: **Settings → Accessibility → Visual effects → Animation effects off**.

OpenDTF ships Microsoft's modern DirectX shader compiler, so its window draws as smoothly as the graphics chip allows. If OpenDTF is still sluggish on your laptop, please [open an issue](https://github.com/Astryx-Labs/opendtf/issues) and say what feels slow (moving around, opening panels, editing, or printing), with your processor and memory from **Task Manager → Performance**.

## Troubleshooting

| What you see | What to do |
|---|---|
| **"uses another driver?"**, or the printer isn't found | The printer is on the Lancelot driver. Close Colorbox, then **Preferences → Printer → Connection → Use with OpenDTF**. |
| **The installer says the printer didn't switch** | OpenDTF's driver is installed, but Colorbox (or its background driver) still had the printer. Close Colorbox, then **Preferences → Printer → Connection → Use with OpenDTF**. The installer now offers to close Colorbox for you first. |
| **"Windows didn't get permission; nothing changed"** | The Windows (UAC) prompt was declined. Click the button again and choose **Yes**. |
| **"Couldn't switch the printer driver (code N)"** | **Help › Export support bundle…** and send it to us: the log has the driver step's exit code and its last messages. |
| **Windows asks to restart after a switch** | Colorbox (or another program) still had the printer open. Restart to finish, and close Colorbox before switching next time. |
| **The driver line doesn't change after a switch** | Click **Check again**, or unplug the USB cable and plug it back in. |
| **"usb: endpoint already in use"** | Fixed in 1.0.0-rc.14. Update to the latest release. |
| **The PowerShell install says "No checksum for …" or "The connection was closed"** | Fixed in 1.0.0-rc.14. Run the install line again. |
| **OpenDTF feels sluggish** | See [Small laptops](#small-laptops-intel-n95-n100-and-similar): power mode, the Intel driver, and closing other programs. |
| **Something else** | [Open an issue](https://github.com/Astryx-Labs/opendtf/issues) with a screenshot and your Windows version. |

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
- **Windows drivers.** OpenDTF's installer and its driver switch change which USB driver Windows uses for the printer (with libwdi, as Zadig does). You make that change at your own risk; switch back to the Lancelot driver to use Colorbox.
- **Not affiliated.** OpenDTF is not made, endorsed, supported or approved by any printer manufacturer, dealer, print-head maker or RIP vendor. Contacting them for support with OpenDTF installed may not be possible. Product and company names are used only to describe compatibility and remain the property of their owners.
- **Your local laws apply.** Where the law doesn't allow some of these exclusions or limitations, they apply to the fullest extent the law permits.

If you don't accept these terms, don't use OpenDTF.
