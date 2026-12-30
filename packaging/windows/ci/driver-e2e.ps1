# CI only (windows runner, administrator): OpenDTF's driver helper end to
# end on a test device, so no real printer is needed.
#
# 1. devgen (Windows Driver Kit) makes a root-enumerated test device with
#    the M1630 board's hardware id, USB\VID_04B4&PID_00F1, and no driver.
# 2. The built OpenDTF.exe, in the helper's CI mode (OPENDTF_DRIVER_TEST=1:
#    the printer is found by its hardware id on any enumerator, and the
#    "Lancelot" driver is the stand-in below, never the vendor's):
#      check (0) -> install from no driver (Windows' own WinUSB, class none)
#      -> check (10) -> restore to the stand-in (all ports, cleanup)
#      -> install --this-port (the class switch USB -> USBDevice)
#      -> restore --this-port -> check (0).
#    Each step is checked on its exit code, %ProgramData%\OpenDTF\driver.log
#    and pnputil's view of the device.
# 3. The stand-in "previous" driver: opendtf_test_prev.inf, a null driver in
#    the USB class matching the same hardware id, signed for the run with a
#    throwaway certificate (Inf2Cat, signtool), added with pnputil.
# 4. No powershell.exe may start while the helper runs (a process watcher).
# Everything made here is removed at the end.
#
#   powershell -ExecutionPolicy Bypass -File driver-e2e.ps1 -Exe <OpenDTF.exe>
param([Parameter(Mandatory)][string]$Exe)
$ErrorActionPreference = 'Stop'
$Exe = (Resolve-Path $Exe).Path
$hwid = 'USB\VID_04B4&PID_00F1'
$work = Join-Path $env:RUNNER_TEMP 'driver-e2e'
New-Item -ItemType Directory -Force $work | Out-Null
$log = Join-Path $env:ProgramData 'OpenDTF\driver.log'
$failures = @()
function Fail($m) { Write-Host "FAIL $m"; $script:failures += $m }
function Ok($m) { Write-Host "ok   $m" }

$kits = Join-Path ${env:ProgramFiles(x86)} 'Windows Kits\10'
function Find($name, $pattern) {
    Get-ChildItem $kits -Recurse -Filter $name -ErrorAction SilentlyContinue |
        Where-Object { $_.FullName -match $pattern } | Sort-Object FullName -Descending | Select-Object -First 1
}
$devgen = Find 'devgen.exe' '\\x64\\'
$inf2cat = Find 'Inf2Cat.exe' '.'
$signtool = Find 'signtool.exe' '\\x64\\'
foreach ($t in @(@('devgen.exe', $devgen), @('Inf2Cat.exe', $inf2cat), @('signtool.exe', $signtool))) {
    if (-not $t[1]) { throw "$($t[0]) not found under $kits (the Windows Driver Kit)" }
    Write-Host "$($t[0]): $($t[1].FullName)"
}

# The helper, in CI mode; its exit code.
function Helper([string[]]$a) {
    $env:OPENDTF_DRIVER_TEST = '1'
    $p = Start-Process -FilePath $Exe -ArgumentList $a -Wait -PassThru -NoNewWindow
    $env:OPENDTF_DRIVER_TEST = $null
    $p.ExitCode
}
# The driver.log lines written since the last call.
$seen = 0
function NewLog {
    if (-not (Test-Path $log)) { return @() }
    $all = @(Get-Content -LiteralPath $log -Encoding UTF8)
    if ($all.Count -le $script:seen) { return , @() }
    $new = $all[$script:seen..($all.Count - 1)]
    $script:seen = $all.Count
    $new | ForEach-Object { Write-Host "  log: $_" }
    , $new
}
function Has($lines, $part, $what) {
    if (@($lines | Where-Object { $_.IndexOf($part, [StringComparison]::OrdinalIgnoreCase) -ge 0 }).Count -gt 0) { Ok $what } else { Fail "$what (no log line with: $part)" }
}
function Devices($inst) {
    $t = (pnputil /enum-devices /instanceid "$inst" /drivers) -join "`n"
    Write-Host $t
    $t
}

$watch = $null
$inst = $null
$oem = $null
$cert = $null
try {
    if (Test-Path $log) { Remove-Item $log }

    # 1. The test device.
    $out = (& $devgen.FullName /add /bus ROOT /hardwareid "$hwid") -join "`n"
    Write-Host $out
    if ($out -match '((ROOT|SWD)\\[^\s]+)') { $inst = $Matches[1] }
    if (-not $inst) {
        $inst = (Get-CimInstance Win32_PnPEntity | Where-Object { $_.HardwareID -contains $hwid } | Select-Object -First 1).PNPDeviceID
    }
    if (-not $inst) { throw "devgen made no device with $hwid" }
    Write-Host "test device: $inst"
    Start-Sleep -Seconds 2

    # The process watcher: no powershell.exe while the helper runs.
    Register-CimIndicationEvent -ClassName Win32_ProcessStartTrace -SourceIdentifier opendtf-procs | Out-Null
    $watch = 'opendtf-procs'

    # 2a. Nothing to switch back yet.
    $c = Helper @('--driver-helper', 'check')
    if ($c -eq 0) { Ok 'check before install: 0' } else { Fail "check before install exited $c" }

    # 2b. Install from no driver: Windows' own WinUSB.
    $c = Helper @('--driver-helper', 'install')
    $l = NewLog
    if ($c -eq 0) { Ok 'install exited 0' } else { Fail "install exited $c" }
    Has $l "path: Windows' own WinUSB (winusb.inf) on $inst, driver before: none" 'install took the native path on the test device'
    Has $l 'class none: winusb.inf lists [' 'winusb.inf listed for a device without a class'
    Has $l 'installed "WinUsb Device"' 'WinUsb Device installed'
    Has $l '(plugged in, WinUSB' 'the after-check sees WinUSB'
    if ((Devices $inst) -match '(?im)winusb\.inf') { Ok 'pnputil: the device uses winusb.inf' } else { Fail 'pnputil: the device does not use winusb.inf' }

    $c = Helper @('--driver-helper', 'check')
    if ($c -eq 10) { Ok 'check after install: 10' } else { Fail "check after install exited $c (want 10)" }

    # 3. The stand-in "previous" driver, signed for this run.
    $pkg = Join-Path $work 'prev'
    New-Item -ItemType Directory -Force $pkg | Out-Null
    Copy-Item (Join-Path $PSScriptRoot 'opendtf_test_prev.inf') $pkg
    $cert = New-SelfSignedCertificate -Type CodeSigningCert -Subject 'CN=OpenDTF CI test driver' -CertStoreLocation Cert:\LocalMachine\My
    $cer = Join-Path $work 'ci.cer'
    Export-Certificate -Cert $cert -FilePath $cer | Out-Null
    Import-Certificate -FilePath $cer -CertStoreLocation Cert:\LocalMachine\Root | Out-Null
    Import-Certificate -FilePath $cer -CertStoreLocation Cert:\LocalMachine\TrustedPublisher | Out-Null
    & $inf2cat.FullName "/driver:$pkg" '/os:10_X64,Server10_X64' '/uselocaltime'
    if ($LASTEXITCODE) { throw "Inf2Cat exited $LASTEXITCODE" }
    & $signtool.FullName sign /sm /s My /sha1 $cert.Thumbprint /fd sha256 (Join-Path $pkg 'opendtf_test_prev.cat')
    if ($LASTEXITCODE) { throw "signtool exited $LASTEXITCODE" }
    $add = (pnputil /add-driver (Join-Path $pkg 'opendtf_test_prev.inf')) -join "`n"
    Write-Host $add
    if ($add -match '(?i)(oem\d+\.inf)') { $oem = $Matches[1] } else { throw 'pnputil did not add the stand-in driver' }

    # 4. Restore (all ports): back to the stand-in, OpenDTF's packages gone.
    $c = Helper @('--driver-helper', 'restore')
    $l = NewLog
    if ($c -eq 0) { Ok 'restore exited 0' } else { Fail "restore exited $c" }
    Has $l 'path: Lancelot driver from the driver store (all ports)' 'restore took the store path'
    Has $l "= opendtf_test_prev.inf) on $inst" 'the stand-in driver installed on the test device'
    Has $l ', opendtf_test_prev.inf)' 'the after-check sees the stand-in'
    if ((Devices $inst) -match "(?im)$oem") { Ok "pnputil: the device uses $oem" } else { Fail "pnputil: the device does not use $oem" }

    # 5. This port only, from the stand-in (class USB): the class switch.
    $c = Helper @('--driver-helper', 'install', '--this-port')
    $l = NewLog
    if ($c -eq 0) { Ok 'install --this-port exited 0' } else { Fail "install --this-port exited $c" }
    Has $l 'install (this port only)' 'this-port mode'
    Has $l 'class {36FC9E60-C465-11CF-8056-444553540000} -> {88BAE032-5A81-49F0-BC3D-A4FF138216D6}' 'the class switch USB -> USBDevice'
    Has $l '(plugged in, WinUSB' 'the after-check sees WinUSB'

    # 6. Back again, this port only.
    $c = Helper @('--driver-helper', 'restore', '--this-port')
    $l = NewLog
    if ($c -eq 0) { Ok 'restore --this-port exited 0' } else { Fail "restore --this-port exited $c" }
    Has $l 'restore (this port only)' 'this-port restore'
    Has $l ', opendtf_test_prev.inf)' 'the after-check sees the stand-in'

    $c = Helper @('--driver-helper', 'check')
    if ($c -eq 0) { Ok 'check at the end: 0' } else { Fail "check at the end exited $c" }

    # 7. No PowerShell started by OpenDTF.
    $starts = @(Get-Event -SourceIdentifier $watch -ErrorAction SilentlyContinue |
        ForEach-Object { $_.SourceEventArgs.NewEvent.ProcessName })
    Write-Host "processes started: $(($starts | Sort-Object -Unique) -join ', ')"
    if ($starts -contains 'powershell.exe') { Fail 'powershell.exe started' } else { Ok 'no powershell.exe' }
} finally {
    if ($watch) { Unregister-Event -SourceIdentifier $watch -ErrorAction SilentlyContinue }
    if ($inst) { & $devgen.FullName /remove /instanceid "$inst" | Out-Host }
    if ($oem) { pnputil /delete-driver $oem /uninstall /force | Out-Host }
    if ($cert) {
        foreach ($store in 'My', 'Root', 'TrustedPublisher') {
            Get-ChildItem "Cert:\LocalMachine\$store" | Where-Object { $_.Thumbprint -eq $cert.Thumbprint } | Remove-Item -ErrorAction SilentlyContinue
        }
    }
}
if ($failures.Count) { Write-Host "$($failures.Count) check(s) failed"; exit 1 }
Write-Host 'driver helper end to end: OK'
