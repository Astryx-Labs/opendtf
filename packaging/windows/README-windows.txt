OpenDTF for Windows
===================

EXPERIMENTAL SOFTWARE, USE AT YOUR OWN RISK. OpenDTF moves real printer
hardware through a reverse-engineered protocol. It can damage your printer,
print head, ink system or cutter, void its warranty, and waste ink and media.
It is provided "AS IS", without warranty of any kind; the authors and
contributors accept no liability for any damage or loss (see LICENSE and
NOTICE). Features and the user interface may change at any time. Stay at the
printer while it runs and keep a hand near the power switch.

OpenDTF.exe       the desktop app
cli\opendtf.exe   the command-line tool (run "cli\opendtf --help")

USB driver (required to print)
------------------------------
OpenDTF talks to the printer (USB 04B4:00F1) through WinUSB, Windows' own
generic USB driver. The installer sets it up ("Install the printer's USB
driver", on by default), whether or not the printer is plugged in.

  * Installed with the printer unplugged? Just plug it in.
  * Skipped the step, or using the zip? Start menu > "Install OpenDTF printer
    driver", or run driver\install-driver.ps1 (right-click > Run with
    PowerShell). It asks for administrator rights once.
  * The printer already uses the vendor's driver (the vendor's software is
    installed)? It keeps it, so that software keeps working. To use OpenDTF
    instead, switch it with Zadig (https://zadig.akeo.ie): Options > List All
    Devices, pick 04B4 00F1, WinUSB, Replace Driver. To go back, open Device
    Manager, right-click the printer > Uninstall device (tick "delete the
    driver"), then reinstall the vendor driver.

See driver\README-driver.txt for details.

Settings are kept in %APPDATA%\OpenDTF. To uninstall, use Settings > Apps >
OpenDTF (installer or install.ps1), or delete the folder (zip). See DISCLAIMER.txt.

Safety: OpenDTF moves real hardware. Stay at the printer the first time you
use it, with the cover closed and a hand near the power switch.

License: Apache License 2.0 (see LICENSE and NOTICE).
https://github.com/Astryx-Labs/opendtf
