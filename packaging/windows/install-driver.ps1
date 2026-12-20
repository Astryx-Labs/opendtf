# Install the WinUSB driver for the printer (USB 04B4:00F1) so OpenDTF can
# reach it. Asks for administrator rights once (Windows needs them to install a
# driver). Uses wdi-simple from libwdi (https://github.com/pbatard/libwdi,
# LGPL-3.0), the library behind Zadig, which sits next to this script.
#
# If the printer is plugged in, it is switched to WinUSB now, also from the
# Lancelot driver (Cypress CyUSB3): the vendor's software (Colorbox) then can't
# reach it until you switch back with restore-vendor-driver.ps1 (or OpenDTF
# Preferences > Printer > Connection). If it isn't plugged in, the driver is
# added to Windows' driver store for when it is; on a PC that also has the
# Lancelot driver, Windows may still pick that one, so plug the printer in and
# run this again.
#
# Colorbox's background driver keeps the printer open while it runs, and then
# Windows can't switch it: the script checks for it first and offers to close
# it. After the install it checks which driver the printer really uses.
#
# Exit codes:
#   0  the printer uses OpenDTF's driver (WinUSB)
#   2  the driver is installed, but the printer is still on another driver
#   3  Colorbox is running and wasn't closed: nothing was changed
#   4  the driver is installed; the printer isn't connected
#   other  wdi-simple failed (its exit code)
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

function Show-Message($text, $icon) {
    if ($Quiet) {
        if ($icon -eq 'Information') { Write-Host $text } else { [Console]::Error.WriteLine($text) }
        return
    }
    Add-Type -AssemblyName PresentationFramework
    [System.Windows.MessageBox]::Show($text, 'OpenDTF', 'OK', $icon) | Out-Null
}

# Processes that keep the printer busy: Colorbox (by name or install folder)
# and whatever listens on its driver's ports (21005 control, 9100 jobs).
function Get-ColorboxProcesses {
    $ids = @()
    foreach ($p in (Get-Process -ErrorAction SilentlyContinue)) {
        $path = $null
        try { $path = $p.Path } catch { $path = $null }
        if ($p.ProcessName -like 'Colorbox*' -or ($path -and $path -match '(?i)\\Colorbox[^\\]*\\')) {
            $ids += $p.Id
        }
    }
    # Port owners count only when they are the vendor's (another program, such
    # as a network print server, may also listen on 9100: never close that).
    $listen = Get-NetTCPConnection -State Listen -LocalPort 21005, 9100 -ErrorAction SilentlyContinue
    foreach ($c in $listen) {
        if ($c.OwningProcess -le 4) { continue }
        $owner = Get-Process -Id $c.OwningProcess -ErrorAction SilentlyContinue
        $opath = $null
        if ($owner) { try { $opath = $owner.Path } catch { $opath = $null } }
        if ($opath -and $opath -match '(?i)colorbox|m1630|lancelot') { $ids += [int]$c.OwningProcess }
    }
    $ids | Where-Object { $_ -ne $PID } | Select-Object -Unique
}

# OEM names (oemNN.inf) of the driver packages whose original name is
# opendtf_printer.inf. pnputil's labels are localized, so match the file names
# within each blank-line-separated block instead of the labels.
function Get-OpenDtfPackages {
    $text = (pnputil /enum-drivers) -join "`n"
    foreach ($block in ($text -split "\n\s*\n")) {
        if ($block -match '(?i)\bopendtf_printer\.inf\b') {
            [regex]::Matches($block, '(?i)\boem\d+\.inf\b') | ForEach-Object { $_.Value.ToLower() }
        }
    }
}

# The plugged-in printer, if any.
function Get-Printer {
    Get-PnpDevice -PresentOnly -ErrorAction SilentlyContinue |
        Where-Object { $_.InstanceId -like 'USB\VID_04B4&PID_00F1*' } | Select-Object -First 1
}

function Get-DeviceProperty($device, $key) {
    $v = (Get-PnpDeviceProperty -InstanceId $device.InstanceId -KeyName $key -ErrorAction SilentlyContinue).Data
    if ($v) { return "$v".ToLower() }
    return ''
}

# 1. Colorbox holds the printer while it runs.
$busy = @(Get-ColorboxProcesses)
if ($busy.Count -gt 0) {
    if ($Quiet) {
        [Console]::Error.WriteLine('Colorbox is still running (its printer driver keeps the printer busy). Close it, then switch the printer to OpenDTF.')
        exit 3
    }
    Add-Type -AssemblyName PresentationFramework
    $answer = [System.Windows.MessageBox]::Show(
        "Colorbox is still running (its printer driver keeps the printer busy). Close it to switch the printer to OpenDTF.`n`nClose Colorbox for you now?",
        'OpenDTF', 'YesNo', 'Warning')
    if ("$answer" -ne 'Yes') { exit 3 }
    foreach ($id in $busy) { Stop-Process -Id $id -Force -ErrorAction SilentlyContinue }
    $deadline = (Get-Date).AddSeconds(10)
    while ((Get-Date) -lt $deadline -and @(Get-ColorboxProcesses).Count -gt 0) { Start-Sleep -Milliseconds 500 }
    if (@(Get-ColorboxProcesses).Count -gt 0) {
        Show-Message "Colorbox didn't close. Close it yourself (and its driver in Task Manager), then try again." 'Warning'
        exit 3
    }
}

# 2. Each run adds a new package to the driver store: remove old OpenDTF
#    packages the printer doesn't use (never the bound one).
$printer = Get-Printer
$bound = ''
if ($printer) {
    $inf = Get-DeviceProperty $printer 'DEVPKEY_Device_DriverInfPath'
    if ($inf) { $bound = Split-Path -Leaf $inf }
}
foreach ($oem in @(Get-OpenDtfPackages | Select-Object -Unique)) {
    if ($oem -ne $bound) { pnputil /delete-driver $oem 2>&1 | Out-Null }
}

# 3. Install (and, with the printer plugged in, bind) WinUSB.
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
if ($p.ExitCode -ne 0) {
    Show-Message "The printer driver could not be installed (code $($p.ExitCode)). Close Colorbox, plug in the printer and try again, or switch it with Zadig (https://zadig.akeo.ie): Options > List All Devices, pick 04B4 00F1, WinUSB, Replace Driver." 'Warning'
    exit $p.ExitCode
}

# 4. Check what the printer really uses (Windows can take a few seconds).
$service = ''
$deadline = (Get-Date).AddSeconds(15)
do {
    $printer = Get-Printer
    if ($printer) { $service = Get-DeviceProperty $printer 'DEVPKEY_Device_Service' } else { $service = '' }
    if ($service -eq 'winusb') { break }
    Start-Sleep -Milliseconds 500
} while ((Get-Date) -lt $deadline)

if ($service -eq 'winusb') {
    Show-Message "The printer now uses OpenDTF's driver. Open OpenDTF to print. To print from Colorbox again, switch back in OpenDTF Preferences > Printer > Connection." 'Information'
    exit 0
}
if (-not $printer) {
    Show-Message "OpenDTF's driver is installed; it will be used when you plug in the printer. If Colorbox's driver is also installed, run this again with the printer connected." 'Information'
    exit 4
}
Show-Message "OpenDTF's driver is installed, but the printer didn't switch yet. Close Colorbox, then in OpenDTF use Preferences > Printer > Connection > Use with OpenDTF (or run this again)." 'Warning'
exit 2
