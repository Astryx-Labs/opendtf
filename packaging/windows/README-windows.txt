OpenDTF for Windows
===================

EXPERIMENTAL SOFTWARE, USE AT YOUR OWN RISK. OpenDTF moves real printer
hardware through a reverse-engineered protocol. It can damage your printer,
print head, ink system or cutter, void its warranty, and waste ink and media.
It is provided "AS IS", without warranty of any kind; the authors and
contributors accept no liability for any damage or loss (see LICENSE and
NOTICE). Features and the user interface may change at any time. Stay at the
printer while it runs and keep a hand near the power switch.

OpenDTF.exe   the desktop app
opendtf.exe   the command-line tool (run "opendtf --help")

USB driver (required to print)
------------------------------
OpenDTF talks to the printer through Windows' generic WinUSB driver, not the
printer vendor's driver. To switch the printer (USB 04b4:00f1) to WinUSB:

  1. Download Zadig from https://zadig.akeo.ie
  2. Options > List All Devices, pick the printer (04B4 00F1).
  3. Choose "WinUSB" and click "Replace Driver".

While the printer uses WinUSB, the vendor's own software can't reach it. To go
back, open Device Manager, right-click the printer > Uninstall device (tick
"delete the driver"), then reinstall the vendor driver.

Settings are kept in %APPDATA%\OpenDTF. To uninstall, use Settings > Apps >
OpenDTF (installer), or delete the folder (zip). See DISCLAIMER.txt.

Safety: OpenDTF moves real hardware. Stay at the printer the first time you
use it, with the cover closed and a hand near the power switch.

License: Apache License 2.0 (see LICENSE and NOTICE).
https://github.com/Astryx-Labs/opendtf
