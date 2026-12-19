# Install the WinUSB driver for the printer (USB 04B4:00F1) so OpenDTF can
# reach it. Asks for administrator rights once (Windows needs them to install a
# driver). Uses wdi-simple from libwdi (https://github.com/pbatard/libwdi,
# LGPL-3.0), the library behind Zadig, which sits next to this script.
#
# If the printer is plugged in and has no driver, it is switched to WinUSB now.
# If it isn't plugged in, the driver is added to Windows' driver store and
# picked up the next time the printer is connected. A printer that already
# uses the vendor's driver keeps it (Device Manager, or Zadig's "Replace
# Driver", switches it).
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
    $p = Start-Process powershell.exe -ArgumentList $psArgs -Verb RunAs -Wait -PassThru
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
            "The printer driver is installed. Plug in the printer (or unplug and replug it) and open OpenDTF.",
            'OpenDTF', 'OK', 'Information') | Out-Null
    } else {
        [System.Windows.MessageBox]::Show(
            "The printer driver could not be installed (code $($p.ExitCode)). If the printer uses the vendor's driver, switch it with Zadig (https://zadig.akeo.ie): Options > List All Devices, pick 04B4 00F1, WinUSB, Replace Driver.",
            'OpenDTF', 'OK', 'Warning') | Out-Null
    }
}
exit $p.ExitCode
