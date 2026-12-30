# Install the WinUSB driver for the printer (USB 04B4:00F1) so OpenDTF can
# reach it. Asks for administrator rights once (Windows needs them to install a
# driver). Uses wdi-simple from libwdi (https://github.com/pbatard/libwdi,
# LGPL-3.0), the library behind Zadig, which sits next to this script.
#
# If the printer is plugged in, it is switched to WinUSB now, also from the
# Lancelot driver (Cypress CyUSB3): the vendor's software (Colorbox) then can't
# reach it until you switch back with restore-vendor-driver.ps1 (or OpenDTF
# Settings > Printers > M1630 > USB driver). If it isn't plugged in, the driver is
# added to Windows' driver store for when it is; on a PC that also has the
# Lancelot driver, Windows may still pick that one, so plug the printer in and
# run this again.
#
# Colorbox's background driver keeps the printer open while it runs, and then
# Windows can't switch it: the script checks for it first and offers to close
# it (with -Quiet, as OpenDTF runs it, it stops before asking for
# administrator rights instead). After the install it checks which driver the
# printer really uses.
#
# Exit codes:
#   0     the printer uses OpenDTF's driver (WinUSB)
#   2     the driver is installed, but the printer is still on another driver
#   3     Colorbox is running and wasn't closed: nothing was changed
#   4     the driver is installed; the printer isn't connected
#   5     -ThisPortOnly: the printer isn't plugged in, so no port to set
#   6     an unexpected error stopped the script (its message is in the result file)
#   7     wdi-simple.exe isn't next to this script (a damaged install)
#   8     Windows wouldn't run wdi-simple.exe (Smart App Control, an
#         application control policy or an antivirus blocked it)
#   1223  Windows didn't get administrator rights (UAC declined): nothing changed
#   other wdi-simple failed (its exit code, a libwdi error such as -9)
#
# With -ResultFile, the messages and a last "EXIT <code>" line are written to
# that file, also by the elevated run: Windows doesn't always hand an
# elevated process's exit code back, so OpenDTF reads it there too.
#
#   powershell -ExecutionPolicy Bypass -File install-driver.ps1 [-Quiet] [-ResultFile <path>] [-ThisPortOnly]
#
# -ThisPortOnly (OpenDTF's USB ports setting): only the USB port the printer
# is plugged into now gets OpenDTF's driver. Windows keeps a driver per port,
# so the printer's other ports keep theirs. OpenDTF's driver package already
# in Windows is reused (no new copy) and no package is removed.
#
# Two more modes, for OpenDTF; neither asks for administrator rights nor
# changes the driver:
#   -CheckColorbox  exit 3 (and the process names on stdout) if Colorbox runs, else 0
#   -CloseColorbox  close Colorbox (its windows first, as clicking X does, then
#                   what's left after 10 s); exit 0 once it's gone, else 3
param(
    [switch]$Quiet,
    [string]$ResultFile = '',
    [switch]$CheckColorbox,
    [switch]$CloseColorbox,
    [switch]$ThisPortOnly
)
$ErrorActionPreference = 'Stop'

# End with this code, recorded in the result file first ("EXIT <code>").
function Exit-With([int]$code) {
    if ($ResultFile) { try { Add-Content -LiteralPath $ResultFile -Value "EXIT $code" } catch { } }
    exit $code
}

function Show-Message($text, $icon) {
    if ($Quiet -or $CheckColorbox -or $CloseColorbox) {
        if ($icon -eq 'Information') { Write-Host $text } else { [Console]::Error.WriteLine($text) }
        # The elevated run's output doesn't reach OpenDTF: it reads this file.
        if ($ResultFile) { try { Add-Content -LiteralPath $ResultFile -Value $text } catch { } }
        return
    }
    Add-Type -AssemblyName PresentationFramework
    [System.Windows.MessageBox]::Show($text, 'OpenDTF', 'OK', $icon) | Out-Null
}

# Processes that keep the printer busy: Colorbox and its driver helper
# (C_M1630 Pro_Driver) by name or install folder, and whatever listens on its
# driver's ports (21005 control, 9100 jobs). The names come first: they need
# no rights, and when they match, the slower path and port scan is skipped.
function Get-ColorboxProcesses {
    $named = @(Get-Process -ErrorAction SilentlyContinue |
        Where-Object { $_.ProcessName -like 'Colorbox*' -or $_.ProcessName -like 'C_M1630*' } |
        ForEach-Object { $_.Id })
    $named = @($named | Where-Object { $_ -ne $PID })
    if ($named.Count -gt 0) { return ($named | Select-Object -Unique) }
    $ids = @()
    foreach ($p in (Get-Process -ErrorAction SilentlyContinue)) {
        $path = $null
        try { $path = $p.Path } catch { $path = $null }
        if ($path -and $path -match '(?i)\\Colorbox[^\\]*\\') { $ids += $p.Id }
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

function Get-ColorboxNames($ids) {
    (@($ids | ForEach-Object { (Get-Process -Id $_ -ErrorAction SilentlyContinue).ProcessName } |
        Where-Object { $_ } | Select-Object -Unique)) -join ', '
}

# Close Colorbox: first ask its windows to close (CloseMainWindow, the same as
# clicking X, so it can shut down cleanly), wait up to 10 s for them, then
# stop what's left (its driver helper has no window). $true once none of it
# runs. Without administrator rights a helper that runs elevated can't be
# stopped: then it's $false.
function Close-Colorbox {
    $busy = @(Get-ColorboxProcesses)
    if ($busy.Count -eq 0) { return $true }
    $windowed = @()
    foreach ($id in $busy) {
        $p = Get-Process -Id $id -ErrorAction SilentlyContinue
        if ($p -and $p.MainWindowHandle -ne [IntPtr]::Zero) {
            try { if ($p.CloseMainWindow()) { $windowed += $id } } catch { }
        }
    }
    $deadline = (Get-Date).AddSeconds(10)
    while ((Get-Date) -lt $deadline -and
        @($windowed | Where-Object { Get-Process -Id $_ -ErrorAction SilentlyContinue }).Count -gt 0) {
        Start-Sleep -Milliseconds 500
    }
    # A few rounds: with the named processes gone, the folder and port scan
    # can find more.
    for ($round = 0; $round -lt 3; $round++) {
        $left = @(Get-ColorboxProcesses)
        if ($left.Count -eq 0) { break }
        foreach ($id in $left) { Stop-Process -Id $id -Force -ErrorAction SilentlyContinue }
        Start-Sleep -Seconds 1
    }
    return (@(Get-ColorboxProcesses).Count -eq 0)
}

$colorboxBusy = "Colorbox is running and holds the printer. Close it, then try again."

# Start wdi-simple; when Windows refuses to run it (Smart App Control and other
# application control policies block unsigned programs, as can an
# antivirus), say so and exit 8.
function Start-Wdi($wdiArgs) {
    try {
        return Start-Process $exe -ArgumentList $wdiArgs -Wait -PassThru -WindowStyle Hidden
    } catch {
        $e = $_.Exception
        $native = 0
        if ($e -is [System.ComponentModel.Win32Exception]) { $native = $e.NativeErrorCode }
        elseif ($e.InnerException -is [System.ComponentModel.Win32Exception]) { $native = $e.InnerException.NativeErrorCode }
        # 4551 an application control policy (Smart App Control, WDAC), 1260
        # a software restriction policy, 225/226 an antivirus.
        if ($native -in 4551, 1260, 225, 226 -or $e.Message -match '(?i)polic|blocked|virus') {
            Show-Message "Windows blocked OpenDTF's driver installer (wdi-simple.exe): $($e.Message)" 'Warning'
            Exit-With 8
        }
        throw
    }
}

# Any unexpected error: say what it was (in the result file too) and exit 6,
# never a bare failure OpenDTF can't explain.
trap {
    Show-Message "The driver install stopped with an error: $($_.Exception.Message)" 'Warning'
    Exit-With 6
}

# OpenDTF's own checks (no administrator rights, nothing installed).
if ($CheckColorbox) {
    $busy = @(Get-ColorboxProcesses)
    if ($busy.Count -gt 0) { Write-Host (Get-ColorboxNames $busy); exit 3 }
    exit 0
}
if ($CloseColorbox) {
    if (Close-Colorbox) { exit 0 }
    Show-Message "Colorbox didn't close ($(Get-ColorboxNames @(Get-ColorboxProcesses))). Close it yourself (and its driver in Task Manager), then try again." 'Warning'
    exit 3
}

# -ThisPortOnly needs the printer plugged in (its port is the one set):
# checked before Windows is asked for permission.
if ($ThisPortOnly -and -not (Get-PnpDevice -PresentOnly -ErrorAction SilentlyContinue |
        Where-Object { $_.InstanceId -like 'USB\VID_04B4&PID_00F1*' })) {
    Show-Message "Plug the printer into the USB port you want to set, then try again." 'Warning'
    Exit-With 5
}

$exe = Join-Path $PSScriptRoot 'wdi-simple.exe'
if (-not (Test-Path $exe)) {
    Show-Message "wdi-simple.exe is missing next to $PSCommandPath. Reinstall OpenDTF, then try again." 'Warning'
    Exit-With 7
}

# 1. Colorbox holds the printer while it runs. -Quiet (OpenDTF): stop before
#    asking for administrator rights, so the answer comes at once. Otherwise
#    the check runs elevated (below), where it can also close Colorbox's
#    driver helper when that runs as administrator.
$admin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole(
    [Security.Principal.WindowsBuiltInRole]::Administrator)
if ($Quiet -and @(Get-ColorboxProcesses).Count -gt 0) {
    Show-Message $colorboxBusy 'Warning'
    Exit-With 3
}

if (-not $admin) {
    $psArgs = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "`"$PSCommandPath`"")
    if ($Quiet) { $psArgs += '-Quiet' }
    if ($ResultFile) { $psArgs += @('-ResultFile', "`"$ResultFile`"") }
    if ($ThisPortOnly) { $psArgs += '-ThisPortOnly' }
    try {
        $p = Start-Process powershell.exe -ArgumentList $psArgs -Verb RunAs -Wait -PassThru -WindowStyle Hidden
    } catch {
        # The UAC prompt was declined (or couldn't be shown).
        Show-Message "Windows didn't get permission; nothing changed. ($($_.Exception.Message))" 'Warning'
        Exit-With 1223
    }
    # The elevated run wrote "EXIT <code>" last; its process exit code can
    # come back empty, so that line counts first.
    $code = $null
    if ($ResultFile -and (Test-Path -LiteralPath $ResultFile)) {
        $last = Get-Content -LiteralPath $ResultFile -ErrorAction SilentlyContinue |
            Where-Object { $_ -match '^EXIT (-?\d+)$' } | Select-Object -Last 1
        if ($last -match '^EXIT (-?\d+)$') { $code = [int]$Matches[1] }
    }
    if ($null -eq $code) {
        if ($null -ne $p.ExitCode) { $code = [int]$p.ExitCode } else {
            Show-Message "The elevated driver install ended without saying how. Try again; if it keeps happening, send the support bundle." 'Warning'
            $code = 6
        }
    }
    exit $code
}

$busy = @(Get-ColorboxProcesses)
if ($busy.Count -gt 0) {
    if ($Quiet) {
        Show-Message $colorboxBusy 'Warning'
        Exit-With 3
    }
    Add-Type -AssemblyName PresentationFramework
    $answer = [System.Windows.MessageBox]::Show(
        "Colorbox is running and holds the printer.`n`nClose Colorbox now?",
        'OpenDTF', 'YesNo', 'Warning')
    if ("$answer" -ne 'Yes') { Exit-With 3 }
    if (-not (Close-Colorbox)) {
        Show-Message "Colorbox didn't close. Close it yourself (and its driver in Task Manager), then try again." 'Warning'
        Exit-With 3
    }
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

# This port only (OpenDTF's Settings › Connection › USB ports): give the
# plugged-in printer this driver. Windows' UpdateDriverForPlugAndPlayDevices
# changes only devices that are present, so the printer's other USB ports
# (each its own device in Windows) keep their drivers. 0 = done, else the
# Win32 error.
function Set-PresentPrinterDriver($infPath) {
    if (-not ('OpenDtf.NewDev' -as [type])) {
        Add-Type -Namespace OpenDtf -Name NewDev -MemberDefinition @'
[DllImport("newdev.dll", CharSet = CharSet.Unicode, SetLastError = true)]
public static extern bool UpdateDriverForPlugAndPlayDevices(IntPtr hwnd, string hardwareId, string fullInfPath, uint installFlags, out bool rebootRequired);
'@
    }
    $reboot = $false
    # INSTALLFLAG_FORCE: both drivers rank the same for this printer.
    if ([OpenDtf.NewDev]::UpdateDriverForPlugAndPlayDevices([IntPtr]::Zero, 'USB\VID_04B4&PID_00F1', $infPath, 1, [ref]$reboot)) { return 0 }
    return [Runtime.InteropServices.Marshal]::GetLastWin32Error()
}

if ($ThisPortOnly) {
    $printer = Get-Printer
    if (-not $printer) {
        Show-Message "Plug the printer into the USB port you want to set, then try again." 'Warning'
        Exit-With 5
    }
    $oem = @(Get-OpenDtfPackages | Select-Object -Unique) | Select-Object -First 1
    if ($oem) {
        $code = Set-PresentPrinterDriver (Join-Path $env:windir "INF\$oem")
        if ($code -ne 0) {
            Show-Message "This port couldn't switch to OpenDTF's driver (Windows error $code). Close Colorbox, replug the printer and try again." 'Warning'
            Exit-With 2
        }
    } else {
        # No OpenDTF package yet: wdi-simple makes one and binds the printer
        # (only the present device, so this port only).
        $dest = Join-Path $env:TEMP 'opendtf-usb-driver'
        $wdiArgs = @('--name', '"DTF printer (OpenDTF)"', '--manufacturer', '"OpenDTF"',
            '--vid', '0x04B4', '--pid', '0x00F1', '--type', '0', '--inf', 'opendtf_printer.inf',
            '--dest', "`"$dest`"", '--timeout', '120000', '--progressbar')
        $p = Start-Wdi $wdiArgs
        Remove-Item -Recurse -Force $dest -ErrorAction SilentlyContinue
        if ($p.ExitCode -ne 0) {
            Show-Message "The printer driver could not be installed (code $($p.ExitCode)). Close Colorbox, plug in the printer and try again." 'Warning'
            Exit-With $p.ExitCode
        }
    }
    $service = ''
    $deadline = (Get-Date).AddSeconds(15)
    do {
        $printer = Get-Printer
        if ($printer) { $service = Get-DeviceProperty $printer 'DEVPKEY_Device_Service' } else { $service = '' }
        if ($service -eq 'winusb') { break }
        Start-Sleep -Milliseconds 500
    } while ((Get-Date) -lt $deadline)
    if ($service -eq 'winusb') {
        Show-Message "This USB port now uses OpenDTF's driver. The printer's other ports keep theirs." 'Information'
        Exit-With 0
    }
    Show-Message "OpenDTF's driver is installed, but this port didn't switch. Close Colorbox, replug the printer and try again." 'Warning'
    Exit-With 2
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
$p = Start-Wdi $wdiArgs
Remove-Item -Recurse -Force $dest -ErrorAction SilentlyContinue
if ($p.ExitCode -ne 0) {
    Show-Message "The printer driver couldn't be installed (code $($p.ExitCode)). Close Colorbox, plug in the printer and try again." 'Warning'
    Exit-With $p.ExitCode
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
    Show-Message "The printer now uses OpenDTF's driver. To print from Colorbox again, switch back in Settings > Printers > M1630 > USB driver." 'Information'
    Exit-With 0
}
if (-not $printer) {
    Show-Message "OpenDTF's driver is installed. It's used when you plug in the printer." 'Information'
    Exit-With 4
}
Show-Message "OpenDTF's driver is installed, but the printer didn't switch. Close Colorbox, then use Settings > Printers > M1630 > USB driver > Use with OpenDTF." 'Warning'
Exit-With 2