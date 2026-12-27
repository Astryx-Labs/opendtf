# OpenDTF installer for Windows 10/11 (x64), run from PowerShell:
#
#   irm https://github.com/Astryx-Labs/opendtf/releases/latest/download/install.ps1 | iex
#
# Downloads this release's Windows zip, checks it against SHA256SUMS.txt,
# installs OpenDTF for the current user (no administrator rights) in
# %LOCALAPPDATA%\Programs\OpenDTF, adds Start menu entries and an entry in
# Settings > Apps (with an uninstaller), and asks which printer you use from
# this PC: 1) M1630 Pro (the default), 2) M1630 (alpha) or 3) none. Either
# printer installs its USB driver (WinUSB, the same for both; that step asks
# for administrator rights once); none sets OpenDTF up for design and export
# only. On a new install the answer goes to %APPDATA%\OpenDTF\first-run.json
# (printer tools on or off, and which printer), so OpenDTF starts without
# asking; an existing install (preferences.json there) keeps its settings.
# Files PowerShell downloads aren't marked as coming from the internet, so
# Windows SmartScreen doesn't stop the install.
#
# Options when run as a file (powershell -File install.ps1 ...):
#   -AcceptDisclaimer  don't ask (you accept DISCLAIMER.txt)
#   -NoDriver          skip the printer question and driver step (OpenDTF
#                      asks which printer on its first launch)
#   -DesignOnly        don't ask: no printer, no driver (design and export only)
#   -NoLaunch          don't offer to open OpenDTF at the end
#   -ZipPath <zip>     install from a local zip instead of downloading
#   -InstallDir <dir>  install somewhere else
param(
    [switch]$AcceptDisclaimer,
    [switch]$NoDriver,
    [switch]$DesignOnly,
    [switch]$NoLaunch,
    [string]$ZipPath,
    [string]$InstallDir = (Join-Path $env:LOCALAPPDATA 'Programs\OpenDTF')
)
$ErrorActionPreference = 'Stop'
# Never stand in the install folder ourselves: a process whose current
# directory is a folder keeps that folder from being removed.
Set-Location -LiteralPath $env:TEMP
$ProgressPreference = 'SilentlyContinue'   # Invoke-WebRequest is far faster without it

# Filled in by packaging/windows/build.ps1 for each release.
$Version = '@VERSION@'
$Tag = '@TAG@'
$Repo = 'Astryx-Labs/opendtf'
$ZipName = "OpenDTF-$Version-windows-x86_64.zip"
# What users see: the release as tagged (1.0.0-rc.9 for a release candidate).
$Shown = $Tag.TrimStart('v')
$Base = "https://github.com/$Repo/releases/download/$Tag"

function Say($m) { Write-Host $m }
# "Which printer do you use from this PC?": 'm1630-pro', 'm1630' or ''
# (none). Enter is the M1630 Pro; y/yes and n/no (the old yes/no question)
# still mean the M1630 Pro and none. No console (a non-interactive run): the
# M1630 Pro, as the old question's default yes.
function AskPrinter {
    Say 'Which printer do you use from this PC?'
    Say ' 1) M1630 Pro'
    Say ' 2) M1630 (alpha)'
    Say ' 3) None, I only design'
    while ($true) {
        try { $a = Read-Host 'Choice [1]' } catch { return 'm1630-pro' }
        if ($null -eq $a) { return 'm1630-pro' }
        switch ($a.Trim().ToLower()) {
            { $_ -in '', '1', 'y', 'yes' } { return 'm1630-pro' }
            { $_ -in '2' } { return 'm1630' }
            { $_ -in '3', 'n', 'no' } { return '' }
            default { Say 'Type 1, 2 or 3 (Enter is 1).' }
        }
    }
}

function Ask($q, $default) {
    $hint = if ($default) { '[Y/n]' } else { '[y/N]' }
    # No console to ask on (a non-interactive run): the default.
    try { $a = Read-Host "$q $hint" } catch { return $default }
    if ([string]::IsNullOrWhiteSpace($a)) { return $default }
    return $a.Trim().ToLower().StartsWith('y')
}

if (-not [Environment]::Is64BitOperatingSystem) { throw 'OpenDTF needs 64-bit Windows 10 or 11.' }

Say ''
Say "OpenDTF $Shown for Windows"
Say '============================'
Say ''
Say 'INDEPENDENT, COMMUNITY SOFTWARE: USE IT AT YOUR OWN RISK. OpenDTF drives'
Say 'real printer hardware through a protocol reverse-engineered for'
Say 'interoperability. It can damage your printer,'
Say 'print head, ink system or cutter, void its warranty, and waste ink and media.'
Say 'It is provided "AS IS", without warranty of any kind; the authors and'
Say 'contributors accept no liability for any damage or loss. Features and the'
Say 'user interface may change at any time. Full text: DISCLAIMER.txt in the'
Say "install folder, and https://opendtf.dev/docs/disclaimer"
Say ''
if (-not $AcceptDisclaimer -and -not (Ask 'Do you accept these terms?' $false)) {
    Say 'Not installed.'
    return
}

if (Get-Process -Name OpenDTF -ErrorAction SilentlyContinue) {
    Say 'OpenDTF is running. Close it, then press Enter.'
    Read-Host | Out-Null
    if (Get-Process -Name OpenDTF -ErrorAction SilentlyContinue) { throw 'OpenDTF is still running; close it and run the installer again.' }
}

$tmp = Join-Path ([IO.Path]::GetTempPath()) ("opendtf-install-" + [Guid]::NewGuid())
New-Item -ItemType Directory -Path $tmp | Out-Null
try {
    if ($ZipPath) {
        $zip = (Resolve-Path $ZipPath).Path
        Say "Using $zip"
    } else {
        $zip = Join-Path $tmp $ZipName
        Say "Downloading $ZipName ..."
        Invoke-WebRequest -UseBasicParsing "$Base/$ZipName" -OutFile $zip
        # GitHub serves release files as application/octet-stream, which
        # Windows PowerShell 5.1 returns as bytes, not text.
        $raw = (Invoke-WebRequest -UseBasicParsing "$Base/SHA256SUMS.txt").Content
        $sums = if ($raw -is [byte[]]) { [Text.Encoding]::UTF8.GetString($raw) } else { [string]$raw }
        $line = ($sums -split "`n") | Where-Object { $_ -match [regex]::Escape($ZipName) } | Select-Object -First 1
        if (-not $line) { throw "No checksum for $ZipName in SHA256SUMS.txt" }
        $want = ($line.Trim() -split '\s+')[0].ToLower()
        $got = (Get-FileHash -Algorithm SHA256 $zip).Hash.ToLower()
        if ($want -ne $got) { throw "Checksum mismatch for $ZipName (expected $want, got $got). Not installed." }
        Say 'Checksum OK.'
    }

    Say "Installing to $InstallDir ..."
    $unz = Join-Path $tmp 'unzipped'
    Expand-Archive -Path $zip -DestinationPath $unz -Force
    $src = Get-ChildItem $unz -Directory | Select-Object -First 1
    if (-not $src -or -not (Test-Path (Join-Path $src.FullName 'OpenDTF.exe'))) { throw 'The zip has no OpenDTF.exe.' }
    if (Test-Path $InstallDir) {
        # Empty the folder rather than delete it. An update helper started
        # by OpenDTF 1.7.1 or earlier stands in the install folder (the Start
        # menu shortcut's working directory), which blocks deleting the
        # folder itself but not its contents. Retry briefly: Explorer or an
        # antivirus scan can hold a file for a moment.
        for ($try = 1; ; $try++) {
            try {
                Get-ChildItem -LiteralPath $InstallDir -Force | Remove-Item -Recurse -Force -ErrorAction Stop
                break
            } catch {
                if ($try -ge 10) { throw }
                Start-Sleep -Milliseconds 500
            }
        }
    }
    New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
    Copy-Item -Recurse -Force (Join-Path $src.FullName '*') $InstallDir
    Get-ChildItem -Recurse -File $InstallDir | Unblock-File
} finally {
    Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
}

$exe = Join-Path $InstallDir 'OpenDTF.exe'
$ico = Join-Path $InstallDir 'OpenDTF.ico'
$ps = Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe'

# Uninstaller: removes the app, its shortcuts and the Settings > Apps entry.
# Settings (%APPDATA%\OpenDTF) stay. If OpenDTF's printer driver is
# installed, it first asks whether to switch the printer back to the Lancelot
# driver so Colorbox can print (default yes; -Quiet or no console: yes), and
# runs restore-vendor-driver.ps1 for that (it asks for administrator rights
# once, and only ever removes OpenDTF's own driver package). Updates never
# run this: they reinstall over the folder.
$uninstall = Join-Path $InstallDir 'uninstall.ps1'
@'
param([switch]$Quiet)
$ErrorActionPreference = 'SilentlyContinue'
$dir = Split-Path -Parent $MyInvocation.MyCommand.Path
Get-Process -Name OpenDTF | Stop-Process -Force
$driverNote = 'The printer driver was not changed.'
$restore = Join-Path $dir 'driver\restore-vendor-driver.ps1'
$ps = Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe'
if (Test-Path $restore) {
    # Exit 10: OpenDTF's driver is installed or the printer is on WinUSB.
    & $ps -NoProfile -ExecutionPolicy Bypass -File $restore -Check
    if ($LASTEXITCODE -eq 10) {
        $yes = $true
        if (-not $Quiet) {
            # No console to ask on (a non-interactive run): yes.
            try { $a = Read-Host 'Switch the printer back to the Lancelot driver so Colorbox can use it? [Y/n]' } catch { $a = '' }
            if (-not [string]::IsNullOrWhiteSpace($a)) { $yes = $a.Trim().ToLower().StartsWith('y') }
        }
        if ($yes) {
            $result = Join-Path ([IO.Path]::GetTempPath()) ('opendtf-restore-' + [Guid]::NewGuid() + '.txt')
            & $ps -NoProfile -ExecutionPolicy Bypass -File $restore -Quiet -ResultFile $result
            $code = $LASTEXITCODE
            $said = (Get-Content -LiteralPath $result -Raw) -as [string]
            Remove-Item -Force $result
            if ($code -eq 0) {
                $driverNote = if ($said) { $said.Trim() } else { 'The printer uses the Lancelot driver again.' }
            } else {
                $driverNote = "The printer couldn't be switched back to the Lancelot driver (code $code). $said".Trim()
            }
        } else {
            $driverNote = "The printer still uses OpenDTF's driver, so Colorbox can't print. To give it back to the Lancelot driver, reinstall OpenDTF and use Preferences > Printer > Connection > Switch back to Lancelot, or run driver\restore-vendor-driver.ps1 from the OpenDTF Windows zip."
        }
    }
}
Remove-Item -Recurse -Force (Join-Path ([Environment]::GetFolderPath('Programs')) 'OpenDTF')
Remove-Item -Force (Join-Path ([Environment]::GetFolderPath('Desktop')) 'OpenDTF.lnk')
Remove-Item -Recurse -Force 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\OpenDTF'
# This script lives in the folder: delete the folder once it has exited.
Start-Process cmd.exe -ArgumentList "/c timeout /t 2 >nul & rmdir /s /q `"$dir`"" -WindowStyle Hidden
Write-Host 'OpenDTF was uninstalled. Your settings in %APPDATA%\OpenDTF were kept.'
Write-Host $driverNote
'@ | Set-Content -Encoding UTF8 $uninstall

# Start menu.
$menu = Join-Path ([Environment]::GetFolderPath('Programs')) 'OpenDTF'
New-Item -ItemType Directory -Force -Path $menu | Out-Null
$shell = New-Object -ComObject WScript.Shell
function Link($name, $target, $arguments, $icon) {
    $l = $shell.CreateShortcut((Join-Path $menu "$name.lnk"))
    $l.TargetPath = $target
    if ($arguments) { $l.Arguments = $arguments }
    # The user's folder, not the install folder: a program started from the
    # shortcut must not stand in the folder an update replaces.
    $l.WorkingDirectory = $env:USERPROFILE
    if ($icon) { $l.IconLocation = $icon }
    $l.Save()
}
Link 'OpenDTF' $exe $null $ico
Link 'OpenDTF README' (Join-Path $InstallDir 'README.txt') $null $null
Link 'Uninstall OpenDTF' $ps "-NoProfile -ExecutionPolicy Bypass -File `"$uninstall`"" $ico
$drvScript = Join-Path $InstallDir 'driver\install-driver.ps1'
if (Test-Path $drvScript) {
    Link 'Install OpenDTF printer driver' $ps "-NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File `"$drvScript`"" $ico
}
$restoreScript = Join-Path $InstallDir 'driver\restore-vendor-driver.ps1'
if (Test-Path $restoreScript) {
    Link 'Switch printer back to Lancelot driver' $ps "-NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File `"$restoreScript`"" $ico
}

# Settings > Apps.
$key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\OpenDTF'
New-Item -Force -Path $key | Out-Null
$size = [int]((Get-ChildItem -Recurse -File $InstallDir | Measure-Object -Sum Length).Sum / 1KB)
$props = @{
    DisplayName = 'OpenDTF'; DisplayVersion = $Shown; Publisher = 'The OpenDTF contributors'
    InstallLocation = $InstallDir; DisplayIcon = $ico
    UninstallString = "`"$ps`" -NoProfile -ExecutionPolicy Bypass -File `"$uninstall`""
    URLInfoAbout = "https://github.com/$Repo"
}
foreach ($p in $props.GetEnumerator()) { New-ItemProperty -Force -Path $key -Name $p.Key -Value $p.Value | Out-Null }
New-ItemProperty -Force -Path $key -Name EstimatedSize -PropertyType DWord -Value $size | Out-Null
New-ItemProperty -Force -Path $key -Name NoModify -PropertyType DWord -Value 1 | Out-Null
New-ItemProperty -Force -Path $key -Name NoRepair -PropertyType DWord -Value 1 | Out-Null

Say ''
Say "OpenDTF $Shown is installed (Start menu > OpenDTF)."

# The printer question's answer for OpenDTF's first launch (read once, then
# removed by the app): printer tools on or off and, with a printer, which
# one ('m1630-pro' or 'm1630'). Only on a new install: never over existing
# settings.
function Write-FirstRun($printerTools, $model) {
    $settings = Join-Path $env:APPDATA 'OpenDTF'
    if (Test-Path (Join-Path $settings 'preferences.json')) { return }
    New-Item -ItemType Directory -Force -Path $settings | Out-Null
    $v = if ($printerTools) { 'true' } else { 'false' }
    $json = "{`"printer_tools`": $v"
    if ($printerTools -and $model) { $json += ", `"printer_model`": `"$model`"" }
    $json += '}'
    # UTF-8 without a byte order mark.
    [IO.File]::WriteAllText((Join-Path $settings 'first-run.json'), $json)
}

$prints = $false
if ($DesignOnly) {
    Write-FirstRun $false $null
} elseif (-not $NoDriver -and (Test-Path $drvScript)) {
    Say ''
    Say 'OpenDTF can drive the Lancelot M1630 Pro and the original M1630 (alpha) directly.'
    Say 'If you only design and export files for another printer or a transfer vendor,'
    Say 'choose 3: no printer driver is installed and OpenDTF hides its printer tools'
    Say '(turn them on later in Settings > Printer tools).'
    $model = AskPrinter
    $prints = [bool]$model
    Write-FirstRun $prints $model
    if (-not $prints) {
        Say 'OpenDTF is set up for design and export only.'
    } elseif ($model -eq 'm1630') {
        Say 'OpenDTF is set up for the original M1630 (alpha). Not yet tried on a real'
        Say 'M1630: watch the first head clean and the first print. Measure its carriage'
        Say 'travel first: Settings > Printer > Calibration > Measure...'
    }
}
if ($prints) {
    Say ''
    Say 'OpenDTF needs the printer''s USB driver (WinUSB, part of Windows). Installing it'
    Say 'switches the printer from the Lancelot driver to OpenDTF''s, and asks for'
    Say 'administrator rights once (close Colorbox first, or Windows asks for a restart).'
    Say 'Colorbox can''t print until you switch back: OpenDTF'
    Say 'Settings > Printer > Connection, or Start menu > Switch printer back to Lancelot driver.'
    & $ps -NoProfile -ExecutionPolicy Bypass -File $drvScript
    $drv = $LASTEXITCODE
    Say ''
    if ($drv -eq 0) {
        Say 'The printer now uses OpenDTF''s driver.'
    } elseif ($drv -eq 2) {
        Say 'OpenDTF''s driver is installed, but the printer didn''t switch yet. Close Colorbox,'
        Say 'then in OpenDTF use Preferences > Printer > Connection > Use with OpenDTF.'
    } elseif ($drv -eq 3) {
        Say 'The printer driver wasn''t changed: Colorbox is still running. Close it, then in'
        Say 'OpenDTF use Preferences > Printer > Connection > Use with OpenDTF.'
    } elseif ($drv -eq 4) {
        Say 'OpenDTF''s driver is installed; it will be used when you plug in the printer. If'
        Say 'OpenDTF can''t reach the printer, use Preferences > Printer > Connection > Use with OpenDTF.'
    } elseif ($drv -eq 1223) {
        Say 'Windows didn''t get permission, so the printer driver wasn''t changed. Install it'
        Say 'later with Start menu > Install OpenDTF printer driver.'
    } else {
        Say "The printer driver could not be installed (code $drv). Close Colorbox, plug in the"
        Say 'printer, then try Start menu > Install OpenDTF printer driver.'
    }
}

if (-not $NoLaunch -and (Ask 'Open OpenDTF now?' $true)) { Start-Process $exe }
