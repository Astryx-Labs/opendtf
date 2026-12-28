OpenDTF printer driver (Windows)
================================

OpenDTF reaches the printer (USB 04B4:00F1) through WinUSB, Microsoft's generic
USB driver that is part of Windows. The installer sets it up for you.

A printer has one driver at a time. Installing OpenDTF's driver while the
printer is plugged in switches it from the Lancelot driver (Cypress CyUSB3,
installed with Colorbox) to WinUSB, and Colorbox can't reach the printer until
you switch back. Close Colorbox before you switch: while it holds the printer,
Windows can't change the driver right away and asks for a restart. Both
directions ask for administrator rights once:

  To OpenDTF:   OpenDTF Settings > Printers > M1630 > USB driver > Use with OpenDTF, or Start menu >
                "Install OpenDTF printer driver", or install-driver.ps1 here.
  To Lancelot:  OpenDTF Settings > Printers > M1630 > USB driver > Switch back to Lancelot, or Start
                menu > "Switch printer back to Lancelot driver", or
                restore-vendor-driver.ps1 here. It removes OpenDTF's driver
                package (opendtf_printer.inf) and lets Windows pick the Lancelot
                driver again; if that driver isn't installed, reinstall it from
                the printer's driver package (Colorbox's USB_Driver folder).

install-driver.ps1 checks for Colorbox (and its background driver) first and
offers to close it, removes OpenDTF driver packages the printer no longer uses,
and afterwards checks which driver the printer really uses. It exits 0 when the
printer uses OpenDTF's driver, 2 when the driver is installed but the printer
didn't switch (close Colorbox and run it again), 3 when Colorbox was left
running and nothing changed, and 4 when the printer isn't connected.

wdi-simple.exe
--------------
wdi-simple.exe is built unmodified from libwdi 1.5.1, the library behind Zadig,
by Pete Batard and contributors: https://github.com/pbatard/libwdi
(source: https://github.com/pbatard/libwdi/tree/v1.5.1). It is licensed under
the GNU Lesser General Public License, version 3 or later (COPYING-LGPL, which
builds on the GNU GPL in COPYING); it is a separate program from OpenDTF, which
is licensed under the GNU AGPL v3 or later. It embeds driver files redistributed
by Microsoft (WinUSB, from the Windows Driver Kit 8.0 redistributable
components), libusb-win32 and libusbK; OpenDTF only installs WinUSB.

To install the driver, wdi-simple creates a certificate on this PC, signs the
driver's catalog with it and adds it to the PC's trusted publishers; the
certificate's private key is deleted right away, so it can't sign anything
else. This is the same method Zadig uses.
