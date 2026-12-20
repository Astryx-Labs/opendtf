# OpenDTF installer for Windows 10/11 (x64), run from PowerShell:
#
#   irm https://github.com/Astryx-Labs/opendtf/releases/latest/download/install.ps1 | iex
#
# Downloads this release's Windows zip, checks it against SHA256SUMS.txt,
# installs OpenDTF for the current user (no administrator rights) in
# %LOCALAPPDATA%\Programs\OpenDTF, adds Start menu entries and an entry in
# Settings > Apps (with an uninstaller), and offers to install the printer's
# USB driver (WinUSB; that step asks for administrator rights once).
# Files PowerShell downloads aren't marked as coming from the internet, so
# Windows SmartScreen doesn't stop the install.
#
# Options when run as a file (powershell -File install.ps1 ...):
#   -AcceptDisclaimer  don't ask (you accept DISCLAIMER.txt)
#   -NoDriver          skip the printer driver step
#   -NoLaunch          don't offer to open OpenDTF at the end
#   -ZipPath <zip>     install from a local zip instead of downloading
#   -InstallDir <dir>  install somewhere else
param(
    [switch]$AcceptDisclaimer,
    [switch]$NoDriver,
    [switch]$NoLaunch,
    [string]$ZipPath,
    [string]$InstallDir = (Join-Path $env:LOCALAPPDATA 'Programs\OpenDTF')
)
$ErrorActionPreference = 'Stop'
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
function Ask($q, $default) {
    $hint = if ($default) { '[Y/n]' } else { '[y/N]' }
    $a = Read-Host "$q $hint"
    if ([string]::IsNullOrWhiteSpace($a)) { return $default }
    return $a.Trim().ToLower().StartsWith('y')
}

if (-not [Environment]::Is64BitOperatingSystem) { throw 'OpenDTF needs 64-bit Windows 10 or 11.' }

Say ''
Say "OpenDTF $Shown for Windows"
Say '============================'
Say ''
Say 'EXPERIMENTAL SOFTWARE, USE AT YOUR OWN RISK. OpenDTF moves real printer'
Say 'hardware through a reverse-engineered protocol. It can damage your printer,'
Say 'print head, ink system or cutter, void its warranty, and waste ink and media.'
Say 'It is provided "AS IS", without warranty of any kind; the authors and'
Say 'contributors accept no liability for any damage or loss. Features and the'
Say 'user interface may change at any time. Full text: DISCLAIMER.txt in the'
Say "install folder, and https://github.com/$Repo#disclaimer"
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
    if (Test-Path $InstallDir) { Remove-Item -Recurse -Force $InstallDir }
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
# Settings (%APPDATA%\OpenDTF) and the printer driver stay.
$uninstall = Join-Path $InstallDir 'uninstall.ps1'
@'
$ErrorActionPreference = 'SilentlyContinue'
$dir = Split-Path -Parent $MyInvocation.MyCommand.Path
Get-Process -Name OpenDTF | Stop-Process -Force
Remove-Item -Recurse -Force (Join-Path ([Environment]::GetFolderPath('Programs')) 'OpenDTF')
Remove-Item -Force (Join-Path ([Environment]::GetFolderPath('Desktop')) 'OpenDTF.lnk')
Remove-Item -Recurse -Force 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\OpenDTF'
# This script lives in the folder: delete the folder once it has exited.
Start-Process cmd.exe -ArgumentList "/c timeout /t 2 >nul & rmdir /s /q `"$dir`"" -WindowStyle Hidden
Write-Host 'OpenDTF was uninstalled. Your settings in %APPDATA%\OpenDTF and the printer driver were kept.'
'@ | Set-Content -Encoding UTF8 $uninstall

# Start menu.
$menu = Join-Path ([Environment]::GetFolderPath('Programs')) 'OpenDTF'
New-Item -ItemType Directory -Force -Path $menu | Out-Null
$shell = New-Object -ComObject WScript.Shell
function Link($name, $target, $arguments, $icon) {
    $l = $shell.CreateShortcut((Join-Path $menu "$name.lnk"))
    $l.TargetPath = $target
    if ($arguments) { $l.Arguments = $arguments }
    $l.WorkingDirectory = $InstallDir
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

if (-not $NoDriver -and (Test-Path $drvScript)) {
    Say ''
    Say 'OpenDTF needs the printer''s USB driver (WinUSB, part of Windows). Installing it'
    Say 'switches the printer from the Lancelot driver to OpenDTF''s, and asks for'
    Say 'administrator rights once (close Colorbox first, or Windows asks for a restart).'
    Say 'Colorbox can''t print until you switch back: OpenDTF'
    Say 'Preferences > Printer > Connection, or Start menu > Switch printer back to Lancelot driver.'
    if (Ask 'Switch the printer to OpenDTF''s driver now?' $true) {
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
        } else {
            Say "The printer driver could not be installed (code $drv). Close Colorbox, plug in the"
            Say 'printer, then try Start menu > Install OpenDTF printer driver.'
        }
    } else {
        Say 'Later: Start menu > Install OpenDTF printer driver.'
    }
}

if (-not $NoLaunch -and (Ask 'Open OpenDTF now?' $true)) { Start-Process $exe }
