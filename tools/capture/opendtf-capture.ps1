# OpenDTF capture helper: records what a printer's own software sends to the
# printer over USB, with a timestamp for each step you mark, then zips it all
# up on your Desktop, to share privately with the OpenDTF team once
# submitting new printers opens (see docs/PRINTER-PROFILES.md). That's how
# OpenDTF learns a new printer.
#
# Run it on the Windows PC that drives the printer, in PowerShell:
#   irm https://github.com/Astryx-Labs/opendtf/raw/main/tools/capture/opendtf-capture.ps1 | iex
# or save this file and run:
#   powershell -ExecutionPolicy Bypass -File opendtf-capture.ps1
#
# It needs USBPcap (https://desowin.org/usbpcap/, free; install it and restart
# Windows first) and administrator rights (it asks).
#
# PRIVACY: while it records, everything on that USB connection is captured:
# the data of whatever is printed (print a test pattern, never customer
# artwork), other USB devices' names and serial numbers, and keystrokes if a
# keyboard shares the connection. Nothing is uploaded: the zip stays on this
# computer until you share it privately. Never attach it to a public GitHub
# issue.
#
# Options:
#   -Vid 04B4        USB vendor ID of the printer (default 04B4, the M1630 board)
#   -ProductId 00F1  USB product ID, to tell several devices apart (optional)
#   -Interface \\.\USBPcap2   use this USBPcap root hub instead of finding it
#   -OutDir <folder> where the zip goes (default: your Desktop)
#   -SelfTest        check the parsing code and exit (needs no USBPcap)
#
# SPDX-License-Identifier: AGPL-3.0-or-later
# Part of OpenDTF, https://github.com/Astryx-Labs/opendtf

param(
    [string]$Vid = '04B4',
    [string]$ProductId = '',
    [string]$Interface = '',
    [string]$OutDir = '',
    [switch]$SelfTest
)

$ErrorActionPreference = 'Stop'
$ScriptVersion = '1.0'
$ScriptUrl = 'https://github.com/Astryx-Labs/opendtf/raw/main/tools/capture/opendtf-capture.ps1'
$UsbPcapCmd = Join-Path $env:ProgramFiles 'USBPcap\USBPcapCMD.exe'
if (-not $UsbPcapCmd -or $UsbPcapCmd -eq 'USBPcap\USBPcapCMD.exe') {
    $UsbPcapCmd = 'C:\Program Files\USBPcap\USBPcapCMD.exe'
}

# ---- parsing USBPcapCMD's extcap output (pure functions, self-tested) ------

# `USBPcapCMD.exe --extcap-interfaces` prints one line per USBPcap root hub:
#   interface {value=\\.\USBPcap1}{display=USBPcap1}
function ConvertFrom-ExtcapInterfaces([string[]]$Lines) {
    $out = @()
    foreach ($l in $Lines) {
        if ($l -match '^interface \{value=([^}]*)\}\{display=([^}]*)\}') {
            $out += [pscustomobject]@{ Value = $Matches[1]; Display = $Matches[2] }
        }
    }
    , $out
}

# `USBPcapCMD.exe --extcap-config --extcap-interface \\.\USBPcap1` prints the
# options, then one line per device on that hub:
#   value {arg=99}{value=3}{display=[3] USB Composite Device}{enabled=true}
# and, for a composite device's functions (not selectable on their own):
#   value {arg=99}{value=3_1}{display=HID Keyboard Device}{enabled=false}{parent=3}
# Only the selectable devices (enabled=true) are returned, with their USB
# address and name (the device's friendly name or description).
function ConvertFrom-ExtcapConfig([string[]]$Lines) {
    $out = @()
    foreach ($l in $Lines) {
        if ($l -match '^value \{arg=99\}\{value=(\d+)\}\{display=\[\d+\] ([^}]*)\}\{enabled=true\}') {
            $out += [pscustomobject]@{ Address = [int]$Matches[1]; Name = $Matches[2].Trim() }
        }
    }
    , $out
}

# The names of everything on a hub (devices and their functions), for the
# record of what else shared the connection. Names only.
function Get-ExtcapNames([string[]]$Lines) {
    $out = @()
    foreach ($l in $Lines) {
        if ($l -match '^value \{arg=99\}\{value=[^}]*\}\{display=([^}]*)\}') {
            $out += ($Matches[1] -replace '^\[\d+\] ', '').Trim()
        }
    }
    , $out
}

# A pcap file cut off mid-record (the capture was stopped while writing) is
# truncated to its last whole record. Returns the number of whole records.
function Repair-PcapFile([string]$Path) {
    $bytes = [IO.File]::ReadAllBytes($Path)
    if ($bytes.Length -lt 24) { return -1 }
    $magic = [BitConverter]::ToUInt32($bytes, 0)
    # 2712847316 = 0xa1b2c3d4: PowerShell reads hex literals that size as a
    # negative Int32, so the magic number is written in decimal.
    if ($magic -ne [uint32]2712847316) { return -1 }
    $pos = 24
    $records = 0
    while ($pos + 16 -le $bytes.Length) {
        $incl = [BitConverter]::ToUInt32($bytes, $pos + 8)
        if ($pos + 16 + $incl -gt $bytes.Length) { break }
        $pos += 16 + $incl
        $records++
    }
    if ($pos -lt $bytes.Length) {
        $fs = [IO.File]::Open($Path, 'Open', 'Write')
        try { $fs.SetLength($pos) } finally { $fs.Dispose() }
    }
    $records
}

function Invoke-SelfTest {
    $script:fail = 0
    function Check($ok, $what) {
        if ($ok) { Write-Host "ok   $what" } else { Write-Host "FAIL $what"; $script:fail++ }
    }
    # Formats as printed by USBPcapCMD 1.5 (USBPcapCMD/cmd.c and enum.c).
    $ifaces = ConvertFrom-ExtcapInterfaces @(
        'extcap {version=1.5.4.0}{help=http://desowin.org/usbpcap/}',
        'interface {value=\\.\USBPcap1}{display=USBPcap1}',
        'interface {value=\\.\USBPcap2}{display=USBPcap2}')
    Check ($ifaces.Count -eq 2) 'two interfaces'
    Check ($ifaces[1].Value -eq '\\.\USBPcap2') 'interface value'
    $cfg = @(
        'arg {number=0}{call=--snaplen}{display=Snapshot length}{tooltip=Snapshot length}{type=unsigned}{default=65535}',
        'arg {number=99}{call=--devices}{display=Attached USB Devices}{tooltip=Select individual devices to capture from}{type=multicheck}',
        'value {arg=99}{value=1}{display=[1] USB Composite Device}{enabled=true}',
        'value {arg=99}{value=1_1}{display=HID Keyboard Device}{enabled=false}{parent=1}',
        'value {arg=99}{value=6}{display=[6] OpenDTF M1630}{enabled=true}')
    $devs = ConvertFrom-ExtcapConfig $cfg
    Check ($devs.Count -eq 2) 'two selectable devices'
    Check ($devs[1].Address -eq 6 -and $devs[1].Name -eq 'OpenDTF M1630') 'device address and name'
    $names = Get-ExtcapNames $cfg
    Check ($names.Count -eq 3 -and $names[1] -eq 'HID Keyboard Device') 'all names on the hub'
    # A pcap with one whole record and a cut-off second one.
    $tmp = [IO.Path]::GetTempFileName()
    try {
        $hdr = [byte[]](0xd4,0xc3,0xb2,0xa1, 2,0, 4,0, 0,0,0,0, 0,0,0,0, 0xff,0xff,0,0, 249,0,0,0)
        $rec = [byte[]](0,0,0,0, 0,0,0,0, 4,0,0,0, 4,0,0,0, 1,2,3,4)
        $cut = [byte[]](0,0,0,0, 0,0,0,0, 8,0,0,0, 8,0,0,0, 1,2)
        [IO.File]::WriteAllBytes($tmp, [byte[]]($hdr + $rec + $cut))
        $n = Repair-PcapFile $tmp
        Check ($n -eq 1) 'pcap keeps the whole record'
        Check ((Get-Item $tmp).Length -eq 44) 'pcap cut-off record removed'
    } finally { Remove-Item $tmp -ErrorAction SilentlyContinue }
    if ($script:fail) { Write-Host "$($script:fail) check(s) failed"; exit 1 }
    Write-Host 'All checks passed.'
    exit 0
}

if ($SelfTest) { Invoke-SelfTest }

# ---- the capture ------------------------------------------------------------

function Say([string]$t) { Write-Host $t }

function Test-Admin {
    $id = [Security.Principal.WindowsIdentity]::GetCurrent()
    (New-Object Security.Principal.WindowsPrincipal $id).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
}

function Format-Size([long]$b) {
    if ($b -ge 1MB) { '{0:N1} MB' -f ($b / 1MB) } elseif ($b -ge 1KB) { '{0:N0} KB' -f ($b / 1KB) } else { "$b bytes" }
}

Say ''
Say "OpenDTF capture helper $ScriptVersion"
Say '============================='

if (-not (Test-Admin)) {
    Say 'Recording USB needs administrator rights. Windows will ask for permission.'
    $self = $PSCommandPath
    if (-not $self) {
        # Run through `irm ... | iex`: run the same script again, elevated.
        Start-Process powershell.exe -Verb RunAs -ArgumentList @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-NoExit', '-Command', "irm $ScriptUrl | iex")
        return
    }
    $argList = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-NoExit', '-File', "`"$self`"", '-Vid', $Vid)
    if ($ProductId) { $argList += @('-ProductId', $ProductId) }
    if ($Interface) { $argList += @('-Interface', "`"$Interface`"") }
    if ($OutDir) { $argList += @('-OutDir', "`"$OutDir`"") }
    Start-Process powershell.exe -Verb RunAs -ArgumentList $argList
    return
}

Say ''
Say 'BEFORE YOU START: what this records'
Say '  - Everything on the printer''s USB connection while it records: the data of'
Say '    whatever is printed. Print a TEST PATTERN, never customer artwork.'
Say '  - The names (and sometimes serial numbers) of other USB devices on the same'
Say '    connection, and keystrokes if a keyboard shares it. Don''t type passwords'
Say '    while it records; if you can, plug the printer into a different USB port'
Say '    than the keyboard.'
Say '  - Anything plugged into that connection while it records is recorded too (so'
Say '    the printer is still caught after it restarts). Don''t plug in phones, drives'
Say '    or other devices until you press D for Done.'
Say '  - Nothing is uploaded. The zip stays on this computer. Only ever share it'
Say '    PRIVATELY with the OpenDTF team, never on a public GitHub issue.'
Say ''
$ok = Read-Host 'Continue? (y/n)'
if ($ok -notmatch '^(y|yes)$') { Say 'Nothing was recorded.'; return }

if (-not (Test-Path $UsbPcapCmd)) {
    Say ''
    Say 'USBPcap isn''t installed. Get it (free) from its official site:'
    Say '  https://desowin.org/usbpcap/'
    Say 'Install it, restart Windows (it only works after a restart), then run this again.'
    return
}
$usbpcapVersion = (Get-Item $UsbPcapCmd).VersionInfo.FileVersion

# The printer, by its USB IDs.
$pattern = "VID_$Vid"
if ($ProductId) { $pattern += "&PID_$ProductId" }
$printerPnp = @(Get-PnpDevice -PresentOnly -ErrorAction SilentlyContinue |
    Where-Object { $_.InstanceId -like "USB\$pattern*" })
if ($printerPnp.Count -eq 0) {
    Say ''
    Say "No printer with USB ID $pattern is plugged in and switched on."
    Say 'Plug it in and switch it on, then run this again. (To record the printer'
    Say 'switching on, start with it on once so it can be found, then switch it off'
    Say 'and on again during the capture: the "Printer power on" step.)'
    return
}
$printerName = $printerPnp[0].FriendlyName
Say ''
Say "Printer found: $printerName ($($printerPnp[0].InstanceId))"

# Which USBPcap root hub has it, and its USB address there.
$hubs = ConvertFrom-ExtcapInterfaces (& $UsbPcapCmd --extcap-interfaces 2>$null)
if ($hubs.Count -eq 0) {
    Say 'USBPcap lists no USB hubs. Restart Windows after installing USBPcap, then try again.'
    return
}
$choice = $null
$hubDevices = @{}
foreach ($h in $hubs) {
    $lines = & $UsbPcapCmd --extcap-config --extcap-interface $h.Value 2>$null
    $hubDevices[$h.Value] = $lines
    if ($Interface -and $h.Value -ne $Interface) { continue }
    foreach ($d in (ConvertFrom-ExtcapConfig $lines)) {
        foreach ($p in $printerPnp) {
            if ($d.Name -and $p.FriendlyName -and $d.Name -eq $p.FriendlyName) {
                $choice = [pscustomobject]@{ Hub = $h.Value; Address = $d.Address; Name = $d.Name }
            }
        }
    }
}
if (-not $choice) {
    Say ''
    Say 'Couldn''t match the printer to a USB hub by name. Pick it from this list:'
    $all = @()
    foreach ($h in $hubs) {
        foreach ($d in (ConvertFrom-ExtcapConfig $hubDevices[$h.Value])) {
            $all += [pscustomobject]@{ Hub = $h.Value; Address = $d.Address; Name = $d.Name }
        }
    }
    for ($i = 0; $i -lt $all.Count; $i++) {
        Say ("  {0,2}) {1}  [{2}, address {3}]" -f ($i + 1), $all[$i].Name, $all[$i].Hub, $all[$i].Address)
    }
    $n = Read-Host 'Number of the printer'
    $idx = 0
    if (-not [int]::TryParse($n, [ref]$idx) -or $idx -lt 1 -or $idx -gt $all.Count) {
        Say 'No printer chosen. Nothing was recorded.'
        return
    }
    $choice = $all[$idx - 1]
}
Say "Recording on $($choice.Hub), USB address $($choice.Address)."

# About this session, for the notes.
Say ''
$vendor = Read-Host 'Which software drives the printer here? (for example Wellprint, Colorbox)'
$settings = Read-Host 'Its print settings for this session, if you know them (speed, passes, white mode)'
$label = Read-Host "A short name for this printer (Enter for `"$printerName`")"
if (-not $label) { $label = $printerName }
$safeLabel = ($label -replace '[^A-Za-z0-9._-]+', '-').Trim('-')
if (-not $safeLabel) { $safeLabel = 'printer' }

$stamp = Get-Date -Format 'yyyyMMdd-HHmm'
$work = Join-Path $env:TEMP "OpenDTF-capture-$safeLabel-$stamp"
New-Item -ItemType Directory -Force -Path $work | Out-Null
$pcap = Join-Path $work 'capture.pcap'
$markers = Join-Path $work 'markers.txt'
$notes = Join-Path $work 'notes.txt'
if (-not $OutDir) { $OutDir = [Environment]::GetFolderPath('Desktop') }
$zip = Join-Path $OutDir "OpenDTF-capture-$safeLabel-$stamp.zip"

function Add-Marker([string]$text) {
    $line = "{0}`t{1}" -f (Get-Date -Format 'yyyy-MM-dd HH:mm:ss.fff'), $text
    Add-Content -Path $markers -Value $line -Encoding UTF8
    $line
}

@(
    "Printer: $label",
    "Software: $vendor",
    "Settings: $settings",
    ''
) | Set-Content -Path $notes -Encoding UTF8

# Only the printer's address, plus devices that appear later (the printer
# gets a new address after it's switched off and on). Its descriptors go in
# first so the capture can be read on its own.
$capArgs = @('-d', $choice.Hub, '-o', "`"$pcap`"", '--devices', "$($choice.Address)", '--capture-from-new-devices', '--inject-descriptors')
$script:proc = $null
$script:done = $false
$started = $null

function Stop-Capture {
    if ($script:proc -and -not $script:proc.HasExited) {
        Stop-Process -Id $script:proc.Id -Force -ErrorAction SilentlyContinue
        $script:proc.WaitForExit(5000) | Out-Null
    }
    Start-Sleep -Milliseconds 300
    if (Test-Path $pcap) {
        $n = Repair-PcapFile $pcap
        if ($n -ge 0) { Say "Capture saved: $n USB records, $(Format-Size (Get-Item $pcap).Length)." }
        else { Say 'Warning: the capture file looks incomplete.' }
    }
}

function Save-Zip {
    if ($script:done) { return }
    $script:done = $true
    $sys = @(
        "OpenDTF capture helper: $ScriptVersion",
        "Windows: $((Get-CimInstance Win32_OperatingSystem).Caption) $((Get-CimInstance Win32_OperatingSystem).Version)",
        "PowerShell: $($PSVersionTable.PSVersion)",
        "USBPcap: $usbpcapVersion",
        "Hub: $($choice.Hub), printer address $($choice.Address)",
        '',
        "Devices with USB ID ${pattern}:"
    )
    foreach ($p in $printerPnp) {
        $drv = (Get-PnpDeviceProperty -InstanceId $p.InstanceId -KeyName 'DEVPKEY_Device_DriverDesc' -ErrorAction SilentlyContinue).Data
        $svc = (Get-PnpDeviceProperty -InstanceId $p.InstanceId -KeyName 'DEVPKEY_Device_Service' -ErrorAction SilentlyContinue).Data
        $sys += "  $($p.FriendlyName) | $($p.InstanceId) | driver: $drv ($svc)"
    }
    $sys += ''
    $sys += "Everything on $($choice.Hub) (names only):"
    foreach ($nm in (Get-ExtcapNames $hubDevices[$choice.Hub])) { $sys += "  $nm" }
    $sys | Set-Content -Path (Join-Path $work 'system.txt') -Encoding UTF8
    if (Test-Path $zip) { Remove-Item $zip -Force }
    Compress-Archive -Path (Join-Path $work '*') -DestinationPath $zip
    Say ''
    Say "Saved: $zip ($(Format-Size (Get-Item $zip).Length))"
    Say 'Keep this zip: submitting new printers opens soon, and opendtf.dev will'
    Say 'say how to send it privately. Never attach it to a public GitHub issue.'
    # Upload: a private upload service is planned; until it opens, the zip
    # stays on this computer.
}

try {
    Say ''
    Say 'Starting the capture (a minimized USBPcap window opens; leave it alone).'
    $script:proc = Start-Process -FilePath $UsbPcapCmd -ArgumentList $capArgs -WindowStyle Minimized -PassThru
    $deadline = (Get-Date).AddSeconds(15)
    while ((Get-Date) -lt $deadline) {
        if ($script:proc.HasExited) { break }
        if ((Test-Path $pcap) -and (Get-Item $pcap).Length -gt 24) { break }
        Start-Sleep -Milliseconds 250
    }
    if ($script:proc.HasExited -or -not (Test-Path $pcap)) {
        Say ''
        Say 'The capture didn''t start. Check that USBPcap is installed and Windows was'
        Say "restarted since, then try again. To see USBPcap's own message, run:"
        Say "  & '$UsbPcapCmd' -d $($choice.Hub) -o test.pcap --devices $($choice.Address)"
        return
    }
    $started = Get-Date
    Add-Marker 'capture started' | Out-Null
    Say 'Recording.'

    $menu = [ordered]@{
        '1' = 'Printer power on / start-up'
        '2' = 'Head clean'
        '3' = 'Nozzle check'
        '4' = 'Ink load'
        '5' = 'Small test print'
        '6' = 'Film feed'
        '7' = 'Scheduled maintenance'
    }
    while ($true) {
        if ($script:proc.HasExited) {
            Say ''
            Say 'Warning: the USBPcap window closed, so the capture stopped.'
            break
        }
        $elapsed = (Get-Date) - $started
        $size = if (Test-Path $pcap) { Format-Size (Get-Item $pcap).Length } else { '0 bytes' }
        Say ''
        Say ("Recording {0:hh\:mm\:ss}, {1}. Pick the step you're about to do, then do it" -f $elapsed, $size)
        Say 'in the printer''s software and wait until the printer is quiet:'
        foreach ($k in $menu.Keys) { Say "  $k  $($menu[$k])" }
        Say '  8  Other (type a name)'
        Say '  N  Add a note (what you saw or heard: the pump, the carriage, how long)'
        Say '  D  Done: stop and save the zip'
        $c = (Read-Host 'Choice').Trim().ToUpper()
        if ($menu.Contains($c)) {
            Say ("  marked: " + (Add-Marker $menu[$c]))
        } elseif ($c -eq '8') {
            $what = Read-Host 'Name of the step'
            if ($what) { Say ("  marked: " + (Add-Marker $what)) }
        } elseif ($c -eq 'N') {
            $note = Read-Host 'Note'
            if ($note) {
                Add-Content -Path $notes -Value ("{0}`t{1}" -f (Get-Date -Format 'yyyy-MM-dd HH:mm:ss.fff'), $note) -Encoding UTF8
                Say '  note saved'
            }
        } elseif ($c -eq 'D') {
            break
        }
    }
    Add-Marker 'capture stopped' | Out-Null
} finally {
    # Also reached on Ctrl+C: the capture is always stopped, and anything
    # recorded is still zipped.
    if ($started) {
        Stop-Capture
        Save-Zip
    } elseif ($script:proc -and -not $script:proc.HasExited) {
        Stop-Capture
    }
}
