OpenDTF printer driver (Windows)
================================

OpenDTF reaches the printer (USB 04B4:00F1) through WinUSB, Microsoft's own
USB driver that is part of Windows. OpenDTF sets it up itself; nothing extra
is installed.

A printer has one driver at a time. Setting OpenDTF's driver switches the
printer's USB port from the Lancelot driver (Cypress CyUSB3, installed with
Colorbox) to WinUSB, and Colorbox can't reach the printer until you switch
back. Close Colorbox first. Plug the printer in and turn it on. Both
directions ask for administrator rights once:

  To OpenDTF:   OpenDTF Settings > Printers > M1630 > USB driver > Use with OpenDTF, or Start menu >
                "Install OpenDTF printer driver", or install-driver.ps1 here (see
                below).
  To Lancelot:  OpenDTF Settings > Printers > M1630 > USB driver > Switch back to Lancelot, or Start
                menu > "Switch printer back to Lancelot driver", or
                restore-vendor-driver.ps1 here. If the Lancelot driver isn't
                installed, reinstall it from the printer's driver package
                (Colorbox's USB_Driver folder).

Both scripts run OpenDTF.exe --driver-helper install (or restore) and show
what happened. Windows blocks running scripts directly, so run them as:

  powershell -NoProfile -ExecutionPolicy Bypass -File "<OpenDTF folder>\driver\install-driver.ps1"
 Each run is logged to %ProgramData%\OpenDTF\driver.log.
