OpenDTF printer driver (Windows)
================================

OpenDTF reaches the printer (USB 04B4:00F1) through WinUSB, Microsoft's generic
USB driver that is part of Windows. The installer sets it up for you. To redo
it (for example after plugging the printer into a PC that skipped the step),
use Start menu > "Install OpenDTF printer driver", or right-click
install-driver.ps1 in this folder > Run with PowerShell. It asks for
administrator rights once.

A printer that already uses the printer vendor's driver keeps it, so the
vendor's software keeps working. To use OpenDTF on such a PC, switch the printer
with Zadig (https://zadig.akeo.ie): Options > List All Devices, pick 04B4 00F1,
WinUSB, Replace Driver. While the printer uses WinUSB, the vendor's software
can't reach it; to go back, open Device Manager, right-click the printer >
Uninstall device (tick "delete the driver"), then reinstall the vendor driver.

wdi-simple.exe
--------------
wdi-simple.exe is built unmodified from libwdi 1.5.1, the library behind Zadig,
by Pete Batard and contributors: https://github.com/pbatard/libwdi
(source: https://github.com/pbatard/libwdi/tree/v1.5.1). It is licensed under
the GNU Lesser General Public License, version 3 or later (COPYING-LGPL, which
builds on the GNU GPL in COPYING); it is a separate program from OpenDTF, which
is licensed under the Apache License 2.0. It embeds driver files redistributed
by Microsoft (WinUSB, from the Windows Driver Kit 8.0 redistributable
components), libusb-win32 and libusbK; OpenDTF only installs WinUSB.

To install the driver, wdi-simple creates a certificate on this PC, signs the
driver's catalog with it and adds it to the PC's trusted publishers; the
certificate's private key is deleted right away, so it can't sign anything
else. This is the same method Zadig uses.
