# Switch the printer (USB 04B4:00F1) back to the Lancelot driver (Cypress
# CyUSB3, installed by the printer's driver package), so the vendor's software
# (Colorbox) can print again. Removes OpenDTF's WinUSB driver package
# (opendtf_printer.inf, installed by install-driver.ps1) from Windows' driver
# store, then asks Windows to pick the printer's driver again. Asks for
# administrator rights once. To switch back to OpenDTF later, run
# install-driver.ps1 (or OpenDTF Preferences > Printer > Connection > Use with OpenDTF).
#
#   powershell -ExecutionPolicy Bypass -File restore-vendor-driver.ps1 [-Quiet]
param([switch]$Quiet)
$ErrorActionPreference = 'Stop'

$admin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole(
    [Security.Principal.WindowsBuiltInRole]::Administrator)
if (-not $admin) {
    $psArgs = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "`"$PSCommandPath`"")
    if ($Quiet) { $psArgs += '-Quiet' }
    $p = Start-Process powershell.exe -ArgumentList $psArgs -Verb RunAs -Wait -PassThru -WindowStyle Hidden
    exit $p.ExitCode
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

$packages = @(Get-OpenDtfPackages | Select-Object -Unique)
foreach ($oem in $packages) {
    pnputil /delete-driver $oem /uninstall /force | Out-Null
}
pnputil /scan-devices | Out-Null
Start-Sleep -Seconds 3
$svc = Get-PrinterService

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
if (-not $Quiet) {
    Add-Type -AssemblyName PresentationFramework
    $icon = if ($ok) { 'Information' } else { 'Warning' }
    [System.Windows.MessageBox]::Show($msg, 'OpenDTF', 'OK', $icon) | Out-Null
} else {
    Write-Host $msg
}
if ($ok) { exit 0 } else { exit 1 }
