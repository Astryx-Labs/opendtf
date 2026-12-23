# Switch the printer (USB 04B4:00F1) back to the Lancelot driver (Cypress
# CyUSB3, installed by the printer's driver package), so the vendor's software
# (Colorbox) can print again. Removes OpenDTF's WinUSB driver package
# (opendtf_printer.inf, installed by install-driver.ps1) from Windows' driver
# store, then asks Windows to pick the printer's driver again. Asks for
# administrator rights once. To switch back to OpenDTF later, run
# install-driver.ps1 (or OpenDTF Preferences > Printer > Connection > Use with OpenDTF).
#
# Only OpenDTF's own package (opendtf_printer.inf) is ever deleted: never the
# Lancelot (CYUSB3) package, which is what Windows switches the printer back to.
# Colorbox doesn't need to be closed for this. If the printer isn't plugged
# in, OpenDTF's package is removed and Windows' record of the printer on
# WinUSB is cleared, so the next time it's plugged in Windows installs it
# afresh and picks the Lancelot driver, if that is installed.
# Each run is logged to %ProgramData%\OpenDTF\restore-vendor-driver.log.
#
# Exit codes: 0 switched back (or removed, printer not plugged in), 1 not
# switched (the message says why), 1223 Windows didn't get administrator rights
# (UAC declined): nothing changed.
#
#   powershell -ExecutionPolicy Bypass -File restore-vendor-driver.ps1 [-Quiet] [-ResultFile <path>]
#
# One more mode, for the uninstallers; it needs no administrator rights and
# changes nothing:
#   -Check  exit 10 if OpenDTF's driver is installed or the printer uses
#           WinUSB (there is something to switch back), else 0
param([switch]$Quiet, [string]$ResultFile = '', [switch]$Check)
$ErrorActionPreference = 'Stop'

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

# The printer's driver service: winusb, cyusb3, none (no driver) or absent
# (not plugged in).
function Get-PrinterService {
    $d = Get-PnpDevice -PresentOnly -ErrorAction SilentlyContinue |
        Where-Object { $_.InstanceId -like 'USB\VID_04B4&PID_00F1*' } | Select-Object -First 1
    if (-not $d) { return 'absent' }
    $svc = (Get-PnpDeviceProperty -InstanceId $d.InstanceId -KeyName 'DEVPKEY_Device_Service' -ErrorAction SilentlyContinue).Data
    if (-not $svc) { return 'none' }
    return "$svc".ToLower()
}

# Non-present printer entries (unplugged) still set up for WinUSB: Windows
# would reuse that setup when the printer comes back, so they are removed and
# the printer is installed afresh, on the best driver left (Lancelot's).
function Get-StalePrinterEntries {
    Get-PnpDevice -ErrorAction SilentlyContinue |
        Where-Object { $_.InstanceId -like 'USB\VID_04B4&PID_00F1*' -and -not $_.Present } |
        Where-Object {
            $svc = (Get-PnpDeviceProperty -InstanceId $_.InstanceId -KeyName 'DEVPKEY_Device_Service' -ErrorAction SilentlyContinue).Data
            "$svc" -ieq 'winusb'
        } | ForEach-Object { $_.InstanceId }
}

function Write-Log($text) {
    try {
        $dir = Join-Path $env:ProgramData 'OpenDTF'
        New-Item -ItemType Directory -Force -Path $dir | Out-Null
        Add-Content -LiteralPath (Join-Path $dir 'restore-vendor-driver.log') -Value ("{0:u} {1}" -f (Get-Date), $text)
    } catch { }
}

if ($Check) {
    # Anything to switch back? (No administrator rights needed.)
    $staged = @(Get-OpenDtfPackages).Count -gt 0
    if ($staged -or (Get-PrinterService) -eq 'winusb') { exit 10 }
    exit 0
}

$admin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole(
    [Security.Principal.WindowsBuiltInRole]::Administrator)
if (-not $admin) {
    $psArgs = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "`"$PSCommandPath`"")
    if ($Quiet) { $psArgs += '-Quiet' }
    if ($ResultFile) { $psArgs += @('-ResultFile', "`"$ResultFile`"") }
    try {
        $p = Start-Process powershell.exe -ArgumentList $psArgs -Verb RunAs -Wait -PassThru -WindowStyle Hidden
    } catch {
        # The UAC prompt was declined (or couldn't be shown).
        $msg = "Windows didn't get permission; nothing changed. ($($_.Exception.Message))"
        if ($Quiet) {
            [Console]::Error.WriteLine($msg)
            if ($ResultFile) { try { Add-Content -LiteralPath $ResultFile -Value $msg } catch { } }
        } else {
            Add-Type -AssemblyName PresentationFramework
            [System.Windows.MessageBox]::Show($msg, 'OpenDTF', 'OK', 'Warning') | Out-Null
        }
        exit 1223
    }
    exit $p.ExitCode
}

$packages = @(Get-OpenDtfPackages | Select-Object -Unique)
foreach ($oem in $packages) {
    pnputil /delete-driver $oem /uninstall /force | Out-Null
}
pnputil /scan-devices | Out-Null
Start-Sleep -Seconds 3
$svc = Get-PrinterService
$stale = @()
if ($svc -eq 'absent' -and $packages.Count -gt 0) {
    foreach ($id in @(Get-StalePrinterEntries)) {
        # Windows 10 2004 and later; older versions keep the entry.
        pnputil /remove-device "$id" | Out-Null
        $stale += $id
    }
}

$ok = $true
if ($packages.Count -eq 0 -and $svc -ne 'winusb') {
    $msg = "OpenDTF's printer driver isn't installed, so there is nothing to switch back."
} elseif ($svc -eq 'cyusb3') {
    $msg = "The printer uses the Lancelot driver again: Colorbox can print. OpenDTF can't reach the printer until you switch back (OpenDTF Preferences > Printer > Connection > Use with OpenDTF)."
} elseif ($svc -eq 'absent') {
    $msg = "OpenDTF's printer driver was removed. When you plug in the printer, Windows uses the Lancelot driver if it's installed."
} elseif ($svc -eq 'winusb') {
    $ok = $false
    $msg = "The printer still uses OpenDTF's driver. Unplug the printer, plug it back in and try again."
} else {
    $ok = $false
    $msg = "OpenDTF's printer driver was removed, but the Lancelot driver isn't installed on this PC. Reinstall it from the printer's driver package (the USB_Driver folder of the Colorbox software)."
}
Write-Log ("removed: {0}; stale entries cleared: {1}; printer driver now: {2}; {3}" -f
    ($(if ($packages.Count) { $packages -join ', ' } else { 'none' })),
    ($(if ($stale.Count) { $stale -join ', ' } else { 'none' })), $svc, $msg)
if (-not $Quiet) {
    Add-Type -AssemblyName PresentationFramework
    $icon = if ($ok) { 'Information' } else { 'Warning' }
    [System.Windows.MessageBox]::Show($msg, 'OpenDTF', 'OK', $icon) | Out-Null
} else {
    Write-Host $msg
    # The elevated run's output doesn't reach OpenDTF: it reads this file.
    if ($ResultFile) { try { Add-Content -LiteralPath $ResultFile -Value $msg } catch { } }
}
if ($ok) { exit 0 } else { exit 1 }
