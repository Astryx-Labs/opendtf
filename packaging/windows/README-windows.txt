OpenDTF for Windows
===================

INDEPENDENT, COMMUNITY SOFTWARE: USE IT AT YOUR OWN RISK. OpenDTF drives real
printer hardware through a protocol reverse-engineered for interoperability. It can damage your printer,
print head, ink system or cutter, void its warranty, and waste ink and media.
It is provided "AS IS", without warranty of any kind; the authors and
contributors accept no liability for any damage or loss (see LICENSE and
NOTICE). Features and the user interface may change at any time. Stay at the
printer while it runs and keep a hand near the power switch.

OpenDTF.exe       the desktop app
cli\opendtf.exe   the command-line tool (run "cli\opendtf --help")
dxcompiler.dll,   Microsoft's DirectX Shader Compiler, redistributed unmodified
dxil.dll          under its license (licenses\dxc): OpenDTF's window compiles its
                  graphics shaders with it

USB driver (required to print)
------------------------------
OpenDTF talks to the printer (USB 04B4:00F1) through WinUSB, Windows' own
generic USB driver. The installer sets it up ("I print on a Lancelot M1630 or
M1630 Pro from this PC: install its USB driver", on by default, then M1630 Pro
or M1630 (alpha)), whether or not the
printer is plugged in. Untick it if you only design and export files: OpenDTF
then starts with its printer tools off (Settings > General > Printer tools turns them on).

A printer has one driver at a time. If the Lancelot driver (installed with
Colorbox) is on this PC, switching to OpenDTF's driver means Colorbox can't
reach the printer until you switch back. You can switch either way at any time:

  * OpenDTF Settings > Printers > M1630 > USB driver > "Use with OpenDTF" or "Switch back to
    Lancelot (for Colorbox)". It shows which driver the printer uses now.
  * Start menu > "Install OpenDTF printer driver" or "Switch printer back to
    Lancelot driver".
  * Or in PowerShell (Windows blocks running the scripts directly):
      powershell -NoProfile -ExecutionPolicy Bypass -File "<OpenDTF folder>\driver\install-driver.ps1"
    (restore-vendor-driver.ps1 switches back the same way).

Close Colorbox before you switch. While it holds the printer, Windows can't
change the driver right away and asks you to restart the PC.

Each switch asks for administrator rights once. Installed with the printer
unplugged? Plug it in; if OpenDTF can't reach it, switch again with the printer
connected.

Keeping Colorbox? You can keep it installed next to OpenDTF (OpenDTF needs about
70 MB); there's no need to uninstall it to make room. Only the driver switch
decides which program can print.

See driver\README-driver.txt for details.

Updates: OpenDTF downloads new stable releases in the background, checks
their signature, and installs them when you restart or quit (never while the
printer prints). Settings > Updates turns that off. The zip shows a notice
instead. On 1.4.0, automatic updates didn't install on Windows (fixed in 1.5):
install 1.5 by hand once; from 1.5 on, updates are automatic.

Settings are kept in %APPDATA%\OpenDTF. To uninstall, use Settings > Apps >
OpenDTF (installer or install.ps1), or delete the folder (zip). If OpenDTF's
printer driver is installed, uninstalling asks whether to switch the printer
back to the Lancelot driver so Colorbox can print (Yes is the default; with the
zip, use Switch back to Lancelot in OpenDTF before you delete the folder). See
DISCLAIMER.txt.

Safety: OpenDTF moves real hardware. Stay at the printer the first time you
use it, with the cover closed and a hand near the power switch.

License: GNU Affero General Public License v3 or later (see LICENSE and NOTICE).
Documentation: https://opendtf.dev
Report a problem: https://opendtf.dev/support (then GitHub issues)
Source code: https://github.com/Astryx-Labs/opendtf
