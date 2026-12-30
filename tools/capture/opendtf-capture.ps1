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
#   -Address 40      the printer's USB address on that hub (with -Interface)
#   -OutDir <folder> where the zip goes (default: your Desktop)
#   -SelfTest        check the parsing code and exit (needs no USBPcap)
#
# SPDX-License-Identifier: AGPL-3.0-or-later
# Part of OpenDTF, https://github.com/Astryx-Labs/opendtf

param(
    [string]$Vid = '04B4',
    [string]$ProductId = '',
    [string]$Interface = '',
    [int]$Address = 0,
    [string]$OutDir = '',
    [switch]$SelfTest
)

$ErrorActionPreference = 'Stop'
$ScriptVersion = '1.2'
$ScriptUrl = 'https://github.com/Astryx-Labs/opendtf/raw/main/tools/capture/opendtf-capture.ps1'
# (A string join, not Join-Path, so -SelfTest also runs where there is no C:.)
$UsbPcapCmd = if ($env:ProgramFiles) { "$($env:ProgramFiles)\USBPcap\USBPcapCMD.exe" } else { 'C:\Program Files\USBPcap\USBPcapCMD.exe' }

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

# Every device on a hub with the names of its functions (the disabled
# `{parent=N}` lines), so a composite device can be told apart by what it
# contains, not by its generic name.
function ConvertFrom-ExtcapTree([string[]]$Lines) {
    $devs = [ordered]@{}
    foreach ($l in $Lines) {
        if ($l -match '^value \{arg=99\}\{value=(\d+)\}\{display=\[\d+\] ([^}]*)\}\{enabled=true\}') {
            $devs[[string]$Matches[1]] = [pscustomobject]@{ Address = [int]$Matches[1]; Name = $Matches[2].Trim(); Children = @() }
        } elseif ($l -match '^value \{arg=99\}\{value=\d+_\d+\}\{display=([^}]*)\}\{enabled=false\}\{parent=(\d+)') {
            $d = $devs[[string]$Matches[2]]
            if ($d) { $d.Children += ($Matches[1] -replace '^\[\d+\] ', '').Trim() }
        }
    }
    , @($devs.Values)
}

# Pick the printer among the hubs' devices. `$Names` are the printer's own
# names from Windows: the device found by VID/PID and its interface functions
# (USB\VID_xxxx&PID_yyyy&MI_nn). A device matches by its name and by every
# function name it shares with the printer; a generic name such as "USB
# Composite Device" alone never picks a device when another one on the hubs
# has the same name. Returns the one best match, or $null (ask the user).
function Select-PrinterDevice($Candidates, [string[]]$Names) {
    $scored = @()
    foreach ($c in $Candidates) {
        $own = [int]($Names -contains $c.Name)
        $kids = @($c.Children | Where-Object { $Names -contains $_ }).Count
        if ($own -or $kids) { $scored += [pscustomobject]@{ C = $c; Own = $own; Kids = $kids } }
    }
    if ($scored.Count -eq 0) { return $null }
    $best = ($scored | Measure-Object -Property Kids -Maximum).Maximum
    $top = @($scored | Where-Object { $_.Kids -eq $best })
    if ($best -eq 0) {
        # By name alone: only when that name is on one device.
        $same = @($Candidates | Where-Object { $_.Name -eq $top[0].C.Name })
        if ($top.Count -eq 1 -and $same.Count -eq 1) { return $top[0].C }
        return $null
    }
    if ($top.Count -eq 1) { return $top[0].C }
    $null
}

# The USBPcap root hubs. `--extcap-interfaces` is read through a process with
# its output redirected (in an elevated window it printed nothing through
# `&`, 2026-12-29); if it still lists none, \\.\USBPcap1..16 are probed with
# `--extcap-config`, which names the devices of each hub that exists.
function Get-UsbPcapHubs([scriptblock]$Run) {
    $hubs = ConvertFrom-ExtcapInterfaces (& $Run @('--extcap-interfaces'))
    if ($hubs.Count -gt 0) { return , $hubs }
    $out = @()
    for ($n = 1; $n -le 16; $n++) {
        $v = "\\.\USBPcap$n"
        $lines = & $Run @('--extcap-config', '--extcap-interface', $v)
        if (@($lines | Where-Object { $_ -match '^arg \{number=99\}' }).Count -gt 0) {
            $out += [pscustomobject]@{ Value = $v; Display = "USBPcap$n" }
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

# What a recording holds so far, read as it grows (USBPcap's pcap format:
# each record has a USBPCAP_BUFFER_PACKET_HEADER: headerLen u16 @0, info u8
# @16 (bit 0: a completion, device to host), bus u16 @17, device u16 @19,
# endpoint u8 @21 (bit 7: IN), transfer u8 @22 (2 control, 3 bulk),
# dataLength u32 @23). `$State` from New-PcapState is updated in place with
# the new whole records since the last call: the printer's addresses (from
# device descriptors with its VID, also after it re-enumerates), and the bulk
# OUT data sent to them (the print data), with the time of the last one.
function New-PcapState {
    [pscustomobject]@{ Offset = 0; Addresses = @{}; BulkOutBytes = [long]0; BulkOutRecords = 0; LastBulkOut = 0.0; Records = 0 }
}

function Update-PcapState($State, [byte[]]$Bytes, [int]$VidNum) {
    $pos = 0
    if ($State.Offset -eq 0) {
        if ($Bytes.Length -lt 24) { return $State }
        $pos = 24
    }
    while ($pos + 16 -le $Bytes.Length) {
        $incl = [BitConverter]::ToUInt32($Bytes, $pos + 8)
        if ($pos + 16 + $incl -gt $Bytes.Length) { break }
        $r = $pos + 16
        if ($incl -ge 27) {
            $hlen = [BitConverter]::ToUInt16($Bytes, $r)
            $info = $Bytes[$r + 16]
            $dev = [BitConverter]::ToUInt16($Bytes, $r + 19)
            $ep = $Bytes[$r + 21]
            $xfer = $Bytes[$r + 22]
            $dlen = [BitConverter]::ToUInt32($Bytes, $r + 23)
            $d = $r + $hlen
            if ($xfer -eq 2 -and ($info -band 1) -and $hlen -lt $incl -and ($incl - $hlen) -ge 12 -and
                $Bytes[$d] -eq 0x12 -and $Bytes[$d + 1] -eq 1) {
                $v = [BitConverter]::ToUInt16($Bytes, $d + 8)
                $prod = [BitConverter]::ToUInt16($Bytes, $d + 10)
                if ($v -eq $VidNum) { $State.Addresses[[int]$dev] = ('{0:X4}:{1:X4}' -f $v, $prod) }
            } elseif ($xfer -eq 3 -and -not ($ep -band 0x80) -and -not ($info -band 1) -and $dlen -gt 0 -and
                ($State.Addresses.Count -eq 0 -or $State.Addresses.ContainsKey([int]$dev))) {
                $State.BulkOutBytes += $dlen
                $State.BulkOutRecords++
                $State.LastBulkOut = [BitConverter]::ToUInt32($Bytes, $pos) + [BitConverter]::ToUInt32($Bytes, $pos + 4) / 1e6
            }
        }
        $State.Records++
        $pos += 16 + $incl
    }
    $State.Offset += $pos
    $State
}

# Read what was added to a recording since the last call (the file stays open
# for USBPcap: shared read).
function Read-PcapGrowth($State, [string]$Path, [int]$VidNum) {
    if (-not (Test-Path $Path)) { return $State }
    $fs = [IO.File]::Open($Path, 'Open', 'Read', 'ReadWrite')
    try {
        if ($fs.Length -le $State.Offset) { return $State }
        [void]$fs.Seek($State.Offset, 'Begin')
        $n = [int][Math]::Min($fs.Length - $State.Offset, 64MB)
        $buf = New-Object byte[] $n
        $got = $fs.Read($buf, 0, $n)
        if ($got -lt $n) { $buf = $buf[0..($got - 1)] }
    } finally { $fs.Dispose() }
    Update-PcapState $State $buf $VidNum
}

# Nothing from the printer is arriving: a step was marked `$Seconds` or more
# ago (unix time `$MarkedAt`) and no print data was recorded since.
function Test-NothingArriving($State, [double]$MarkedAt, [double]$Now, [int]$Seconds) {
    ($MarkedAt -gt 0) -and ($Now - $MarkedAt -ge $Seconds) -and ($State.LastBulkOut -lt $MarkedAt)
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
    # Two composite devices with the same name: only the one whose function
    # is the printer's is picked; the name alone is ambiguous.
    $tree = ConvertFrom-ExtcapTree @(
        'value {arg=99}{value=3}{display=[3] USB Composite Device}{enabled=true}',
        'value {arg=99}{value=3_1}{display=HID Keyboard Device}{enabled=false}{parent=3}',
        'value {arg=99}{value=40}{display=[40] USB Composite Device}{enabled=true}',
        'value {arg=99}{value=40_1}{display=EPSON ET-2800 Series}{enabled=false}{parent=40}',
        'value {arg=99}{value=40_2}{display=USB Printing Support}{enabled=false}{parent=40}')
    Check ($tree.Count -eq 2 -and $tree[1].Children.Count -eq 2) 'device tree with functions'
    $pick = Select-PrinterDevice $tree @('USB Composite Device', 'EPSON ET-2800 Series', 'USB Printing Support')
    Check ($pick -and $pick.Address -eq 40) 'composite printer picked by its functions'
    $pick = Select-PrinterDevice $tree @('USB Composite Device')
    Check ($null -eq $pick) 'a generic name alone is ambiguous'
    $one = ConvertFrom-ExtcapTree @('value {arg=99}{value=6}{display=[6] OpenDTF M1630}{enabled=true}',
        'value {arg=99}{value=3}{display=[3] USB Composite Device}{enabled=true}')
    $pick = Select-PrinterDevice $one @('OpenDTF M1630')
    Check ($pick -and $pick.Address -eq 6) 'a unique name still matches'
    # Hubs: an empty --extcap-interfaces falls back to probing.
    $fake = {
        param($a)
        if ($a[0] -eq '--extcap-interfaces') { return @() }
        if ($a[2] -eq '\\.\USBPcap2') { return @('arg {number=99}{call=--devices}{display=Attached USB Devices}{type=multicheck}') }
        @()
    }
    $hubs = Get-UsbPcapHubs $fake
    Check ($hubs.Count -eq 1 -and $hubs[0].Value -eq '\\.\USBPcap2') 'hubs found by probing when the list is empty'
    $fake2 = { param($a) if ($a[0] -eq '--extcap-interfaces') { @('interface {value=\\.\USBPcap1}{display=USBPcap1}') } else { @() } }
    Check ((Get-UsbPcapHubs $fake2).Count -eq 1) 'hubs from the list when it has them'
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
    # Print data in a recording (USBPcap records): descriptors only, as in an
    # empty capture; then bulk OUT to the printer; then after it re-enumerates.
    $hdr = [byte[]](0xd4,0xc3,0xb2,0xa1, 2,0, 4,0, 0,0,0,0, 0,0,0,0, 0xff,0xff,0,0, 249,0,0,0)
    function Rec([double]$t, [byte[]]$usb) {
        $sec = [uint32][Math]::Floor($t); $us = [uint32](($t - $sec) * 1e6)
        $len = [BitConverter]::GetBytes([uint32]$usb.Length)
        [byte[]]([BitConverter]::GetBytes($sec) + [BitConverter]::GetBytes($us) + $len + $len + $usb)
    }
    function UsbHdr([int]$hlen, [byte]$info, [int]$dev, [byte]$ep, [byte]$xfer, [int]$dlen) {
        $h = New-Object byte[] $hlen
        [BitConverter]::GetBytes([uint16]$hlen).CopyTo($h, 0)
        $h[16] = $info
        [BitConverter]::GetBytes([uint16]1).CopyTo($h, 17)
        [BitConverter]::GetBytes([uint16]$dev).CopyTo($h, 19)
        $h[21] = $ep; $h[22] = $xfer
        [BitConverter]::GetBytes([uint32]$dlen).CopyTo($h, 23)
        $h
    }
    $devDesc = [byte[]](0x12,1, 0x10,2, 0,0,0,0x40, 0xb4,4, 0xf1,0, 0,0, 1,2,0,1)
    $descOnly = $hdr + (Rec 100 ([byte[]]((UsbHdr 28 1 17 0x80 2 18) + $devDesc)))
    $st = Update-PcapState (New-PcapState) $descOnly 0x04B4
    Check ($st.Addresses[17] -eq '04B4:00F1' -and $st.BulkOutBytes -eq 0) 'descriptors only: the printer, no print data'
    Check (Test-NothingArriving $st 110 160 45) 'nothing arriving 50 s after the print started: warned'
    Check (-not (Test-NothingArriving $st 110 130 45)) 'not warned before the wait is over'
    $data = New-Object byte[] 512
    $more = Rec 120 ([byte[]]((UsbHdr 27 0 17 0x02 3 512) + $data))
    $other = Rec 121 ([byte[]]((UsbHdr 27 0 5 0x01 3 64) + (New-Object byte[] 64)))
    $st = Update-PcapState $st ([byte[]]($more + $other)) 0x04B4
    Check ($st.BulkOutBytes -eq 512 -and $st.BulkOutRecords -eq 1) 'bulk OUT to the printer counted; another device not'
    Check (-not (Test-NothingArriving $st 110 170 45)) 'print data after the mark: no warning'
    # Read in pieces as it grows; the printer comes back at a new address.
    $again = (Rec 200 ([byte[]]((UsbHdr 28 1 18 0x80 2 18) + $devDesc))) + (Rec 201 ([byte[]]((UsbHdr 27 0 18 0x02 3 512) + $data)))
    $st2 = New-PcapState
    $all = [byte[]]($descOnly + $more + $again)
    $st2 = Update-PcapState $st2 ([byte[]]$all[0..99]) 0x04B4
    $st2 = Update-PcapState $st2 ([byte[]]$all[$st2.Offset..($all.Length - 1)]) 0x04B4
    Check ($st2.Addresses.ContainsKey(18) -and $st2.BulkOutBytes -eq 1024) 'read as it grows; new address after a restart'
    Check ([Math]::Abs($st2.LastBulkOut - 201) -lt 0.01) 'time of the last print data'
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
    if ($Address -gt 0) { $argList += @('-Address', $Address) }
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

# USBPcapCMD's output, read through a process (see Get-UsbPcapHubs).
$runUsbPcap = {
    param([string[]]$a)
    $psi = New-Object Diagnostics.ProcessStartInfo
    $psi.FileName = $UsbPcapCmd
    $psi.Arguments = ($a | ForEach-Object { if ($_ -match ' ') { "`"$_`"" } else { $_ } }) -join ' '
    $psi.UseShellExecute = $false
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $psi.CreateNoWindow = $true
    try {
        $pr = [Diagnostics.Process]::Start($psi)
        $text = $pr.StandardOutput.ReadToEnd()
        $pr.WaitForExit(10000) | Out-Null
        @($text -split "`r?`n" | Where-Object { $_ })
    } catch { @() }
}

# The printer's names in Windows: the device and its interface functions
# (same VID/PID, &MI_nn), to recognize it on the hub.
$printerNames = @()
foreach ($p in $printerPnp) {
    if ($p.FriendlyName) { $printerNames += $p.FriendlyName }
    $base = ($p.InstanceId -split '\\')[1]
    if ($base) {
        $printerNames += @(Get-PnpDevice -PresentOnly -ErrorAction SilentlyContinue |
            Where-Object { $_.InstanceId -like "USB\$base&MI_*" -and $_.FriendlyName } |
            ForEach-Object { $_.FriendlyName })
    }
}
$printerNames = @($printerNames | Select-Object -Unique)

# Which USBPcap root hub has it, and its USB address there.
$hubs = Get-UsbPcapHubs $runUsbPcap
if ($hubs.Count -eq 0) {
    Say 'USBPcap lists no USB hubs. Restart Windows after installing USBPcap, then try again.'
    Say "(Or name the hub and address yourself: -Interface \\.\USBPcap1 -Address 40.)"
    return
}
$choice = $null
$hubDevices = @{}
$candidates = @()
foreach ($h in $hubs) {
    $lines = & $runUsbPcap @('--extcap-config', '--extcap-interface', $h.Value)
    $hubDevices[$h.Value] = $lines
    if ($Interface -and $h.Value -ne $Interface) { continue }
    foreach ($d in (ConvertFrom-ExtcapTree $lines)) {
        $candidates += [pscustomobject]@{ Hub = $h.Value; Address = $d.Address; Name = $d.Name; Children = $d.Children }
    }
}
if ($Interface -and $Address -gt 0) {
    $choice = [pscustomobject]@{ Hub = $Interface; Address = $Address; Name = $printerName }
} else {
    $choice = Select-PrinterDevice $candidates $printerNames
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
# first so the capture can be read on its own. If no print data arrives that
# way (2026-12-30: an original M1630 recorded nothing with the address
# filter, while a whole-connection recording on the same PC had worked), the
# helper says so and offers to record the whole USB connection instead
# (`-A`), in a new part (capture-2.pcap, …).
$vidNum = [Convert]::ToInt32($Vid, 16)
$script:proc = $null
$script:done = $false
$script:part = 0
$script:parts = @()
$script:whole = $false
$script:state = $null
$started = $null

function Get-CaptureArgs([string]$Path, [bool]$Whole) {
    if ($Whole) { return @('-d', $choice.Hub, '-o', "`"$Path`"", '-A', '--inject-descriptors') }
    @('-d', $choice.Hub, '-o', "`"$Path`"", '--devices', "$($choice.Address)", '--capture-from-new-devices', '--inject-descriptors')
}

# Start a recording part; $false if USBPcap didn't start.
function Start-CapturePart([bool]$Whole) {
    $script:part++
    $name = if ($script:part -eq 1) { 'capture.pcap' } else { "capture-$($script:part).pcap" }
    $path = Join-Path $work $name
    $script:proc = Start-Process -FilePath $UsbPcapCmd -ArgumentList (Get-CaptureArgs $path $Whole) -WindowStyle Minimized -PassThru
    $deadline = (Get-Date).AddSeconds(15)
    while ((Get-Date) -lt $deadline) {
        if ($script:proc.HasExited) { break }
        if ((Test-Path $path) -and (Get-Item $path).Length -gt 24) { break }
        Start-Sleep -Milliseconds 250
    }
    if ($script:proc.HasExited -or -not (Test-Path $path)) { return $false }
    $script:parts += $path
    $script:whole = $Whole
    $script:state = New-PcapState
    $true
}

function Stop-UsbPcap {
    if ($script:proc -and -not $script:proc.HasExited) {
        Stop-Process -Id $script:proc.Id -Force -ErrorAction SilentlyContinue
        $script:proc.WaitForExit(5000) | Out-Null
    }
    Start-Sleep -Milliseconds 300
}

# Print data recorded in all parts: (bytes, records).
function Get-PrintData {
    $bytes = [long]0; $recs = 0
    foreach ($p in $script:parts) {
        $st = Read-PcapGrowth (New-PcapState) $p $vidNum
        $bytes += $st.BulkOutBytes; $recs += $st.BulkOutRecords
    }
    , @($bytes, $recs)
}

function Stop-Capture {
    Stop-UsbPcap
    foreach ($p in $script:parts) {
        $n = Repair-PcapFile $p
        $leaf = Split-Path -Leaf $p
        if ($n -ge 0) { Say "Saved ${leaf}: $n USB records, $(Format-Size (Get-Item $p).Length)." }
        else { Say "Warning: $leaf looks incomplete." }
    }
    $pd = Get-PrintData
    $script:printData = $pd
    if ($pd[0] -eq 0) {
        Say ''
        Say 'WARNING: this recording holds no print data from the printer. Please send'
        Say 'the zip anyway (it helps us see why), then run the helper again and choose'
        Say 'W (record the whole USB connection) before you print.'
    } else {
        Say "Print data recorded: $(Format-Size $pd[0]) in $($pd[1]) USB transfers."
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
        "Recording: $(if ($script:whole) { 'the whole USB connection (-A)' } else { 'the printer only (--devices)' }), parts: $(($script:parts | ForEach-Object { Split-Path -Leaf $_ }) -join ', ')",
        "Print data recorded: $(if ($script:printData) { "$($script:printData[0]) bytes in $($script:printData[1]) bulk OUT transfers" } else { 'unknown' })",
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

# One menu key, while watching the recording: every 5 s the new records are
# read, and once a step was marked (or a note written) 45 s ago with no print
# data since, the helper says so, once per step. Without a console (no
# KeyAvailable), a plain Read-Host.
$script:markedAt = 0.0
$script:warned = $false
function Get-UnixNow { ([DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()) / 1000.0 }
function Watch-Recording {
    if (-not $script:parts) { return }
    $script:state = Read-PcapGrowth $script:state $script:parts[-1] $vidNum
    if (-not $script:warned -and (Test-NothingArriving $script:state $script:markedAt (Get-UnixNow) 45)) {
        $script:warned = $true
        Say ''
        Say 'WARNING: nothing from the printer is reaching the recording (no print data'
        Say 'for 45 s since your last step).'
        if (-not $script:whole) {
            Say '  Press W to record the whole USB connection instead (keystrokes of a'
            Say '  keyboard on the same connection are recorded too: don''t type passwords),'
            Say '  then do the step again.'
        } else {
            Say '  Check that the printer''s software prints to this printer, or try another USB port.'
        }
        Write-Host -NoNewline 'Choice: '
    }
}
function Read-Choice {
    try { [void][Console]::KeyAvailable } catch { return (Read-Host 'Choice').Trim().ToUpper() }
    Write-Host -NoNewline 'Choice: '
    $tick = [Diagnostics.Stopwatch]::StartNew()
    while ($true) {
        if ([Console]::KeyAvailable) {
            $k = [Console]::ReadKey($true)
            Write-Host $k.KeyChar
            return ([string]$k.KeyChar).Trim().ToUpper()
        }
        if ($script:proc.HasExited) { Write-Host ''; return '' }
        if ($tick.ElapsedMilliseconds -ge 5000) { $tick.Restart(); Watch-Recording }
        Start-Sleep -Milliseconds 200
    }
}
function Set-Marked { $script:markedAt = Get-UnixNow; $script:warned = $false }

try {
    Say ''
    Say 'Starting the capture (a minimized USBPcap window opens; leave it alone).'
    if (-not (Start-CapturePart $false)) {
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
        Watch-Recording
        $elapsed = (Get-Date) - $started
        $size = 0
        foreach ($p in $script:parts) { if (Test-Path $p) { $size += (Get-Item $p).Length } }
        Say ''
        Say ("Recording {0:hh\:mm\:ss}, {1}, print data {2}. Pick the step you're about to do," -f $elapsed, (Format-Size $size), (Format-Size $script:state.BulkOutBytes))
        Say 'then do it in the printer''s software and wait until the printer is quiet:'
        foreach ($k in $menu.Keys) { Say "  $k  $($menu[$k])" }
        Say '  8  Other (type a name)'
        Say '  N  Add a note (what you saw or heard: the pump, the carriage, how long)'
        if (-not $script:whole) { Say '  W  Record the whole USB connection (if no print data arrives)' }
        Say '  D  Done: stop and save the zip'
        $c = Read-Choice
        if ($menu.Contains($c)) {
            Say ("  marked: " + (Add-Marker $menu[$c]))
            Set-Marked
        } elseif ($c -eq '8') {
            $what = Read-Host 'Name of the step'
            if ($what) { Say ("  marked: " + (Add-Marker $what)); Set-Marked }
        } elseif ($c -eq 'N') {
            $note = Read-Host 'Note'
            if ($note) {
                Add-Content -Path $notes -Value ("{0}`t{1}" -f (Get-Date -Format 'yyyy-MM-dd HH:mm:ss.fff'), $note) -Encoding UTF8
                Say '  note saved'
                Set-Marked
            }
        } elseif ($c -eq 'W' -and -not $script:whole) {
            Say '  Switching to the whole USB connection (a new part of the recording)...'
            Stop-UsbPcap
            if (Start-CapturePart $true) {
                Say ("  marked: " + (Add-Marker 'recording the whole USB connection'))
                Say '  Now do the step again.'
            } else {
                Say '  USBPcap didn''t start for the whole connection; the recording stopped.'
                break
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
