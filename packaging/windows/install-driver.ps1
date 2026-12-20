# Install the WinUSB driver for the printer (USB 04B4:00F1) so OpenDTF can
# reach it. Asks for administrator rights once (Windows needs them to install a
# driver). Uses wdi-simple from libwdi (https://github.com/pbatard/libwdi,
# LGPL-3.0), the library behind Zadig, which sits next to this script.
#
# If the printer is plugged in, it is switched to WinUSB now, also from the
# Lancelot driver (Cypress CyUSB3): the vendor's software (Colorbox) then can't
# reach it until you switch back with restore-vendor-driver.ps1 (or OpenDTF
# Preferences > Printer > Connection). If it isn't plugged in, the driver is added to
# Windows' driver store for when it is; on a PC that also has the Lancelot
# driver, Windows may still pick that one, so plug the printer in and run this
# again.
#
#   powershell -ExecutionPolicy Bypass -File install-driver.ps1 [-Quiet]
param([switch]$Quiet)
$ErrorActionPreference = 'Stop'

$exe = Join-Path $PSScriptRoot 'wdi-simple.exe'
if (-not (Test-Path $exe)) { throw "wdi-simple.exe not found next to $PSCommandPath" }

$admin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole(
    [Security.Principal.WindowsBuiltInRole]::Administrator)
if (-not $admin) {
    $psArgs = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "`"$PSCommandPath`"")
    if ($Quiet) { $psArgs += '-Quiet' }
    $p = Start-Process powershell.exe -ArgumentList $psArgs -Verb RunAs -Wait -PassThru -WindowStyle Hidden
    exit $p.ExitCode
}

$dest = Join-Path $env:TEMP 'opendtf-usb-driver'
$wdiArgs = @(
    '--name', '"DTF printer (OpenDTF)"',
    '--manufacturer', '"OpenDTF"',
    '--vid', '0x04B4', '--pid', '0x00F1',
    '--type', '0',
    '--inf', 'opendtf_printer.inf',
    '--dest', "`"$dest`"",
    '--timeout', '120000',
    '--progressbar'
)
$p = Start-Process $exe -ArgumentList $wdiArgs -Wait -PassThru -WindowStyle Hidden
Remove-Item -Recurse -Force $dest -ErrorAction SilentlyContinue
$ok = $p.ExitCode -eq 0
if (-not $Quiet) {
    Add-Type -AssemblyName PresentationFramework
    if ($ok) {
        [System.Windows.MessageBox]::Show(
            "The printer now uses OpenDTF's driver. Plug in the printer (or unplug and replug it) and open OpenDTF. To print from Colorbox again, switch back in OpenDTF Preferences > Printer > Connection.",
            'OpenDTF', 'OK', 'Information') | Out-Null
    } else {
        [System.Windows.MessageBox]::Show(
            "The printer driver could not be installed (code $($p.ExitCode)). Plug in the printer and try again, or switch it with Zadig (https://zadig.akeo.ie): Options > List All Devices, pick 04B4 00F1, WinUSB, Replace Driver.",
            'OpenDTF', 'OK', 'Warning') | Out-Null
    }
}
exit $p.ExitCode
