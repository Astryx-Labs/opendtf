# End-to-end Windows update test (CI): install the previous stable release,
# start it the way its Start menu shortcut did (standing in the install
# folder, the 1.7.1 bug), let it find, download and verify the new release
# by itself, close it (that installs the update with the old release's own
# helper and the new release's installer), then check the installed
# OpenDTF.exe is the new release's. Needs `gh` and GH_TOKEN.
#
#   e2e-update.ps1 -Repo owner/name -New v1.7.2 [-Prev v1.7.1] -Kind script|setup
param(
    [Parameter(Mandatory)][string]$Repo,
    [Parameter(Mandatory)][string]$New,
    [string]$Prev,
    [ValidateSet('script', 'setup')][string]$Kind = 'script'
)
$repo = $Repo
$new = $New
$prev = $Prev
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
if (-not $prev) {
    $prev = gh release list -R $repo --exclude-pre-releases --exclude-drafts --limit 20 --json tagName --jq '.[].tagName' |
        Where-Object { $_ -ne $new } | Select-Object -First 1
}
if (-not $prev) { Write-Host 'no previous stable release: nothing to update from'; exit 0 }
Write-Host "updating $prev -> $new ($Kind)"
$tmp = Join-Path $env:RUNNER_TEMP 'e2e'
New-Item -ItemType Directory -Force $tmp | Out-Null
# This release's files and checksums (what the update must install).
gh release download $new -R $repo -D $tmp -p 'SHA256SUMS.txt' -p '*windows-x86_64.zip'
if ($LASTEXITCODE) { throw "couldn't download $new" }
$sums = @{}
Get-Content (Join-Path $tmp 'SHA256SUMS.txt') | ForEach-Object {
  if ($_ -match '^([0-9a-fA-F]{64})\s+\*?(.+)$') { $sums[$Matches[2].Trim()] = $Matches[1].ToUpper() }
}
$zip = Get-ChildItem $tmp -Filter '*windows-x86_64.zip' | Select-Object -First 1
Expand-Archive $zip.FullName (Join-Path $tmp 'new') -Force
$newExe = Get-ChildItem (Join-Path $tmp 'new') -Recurse -Filter 'OpenDTF.exe' | Select-Object -First 1
$want = (Get-FileHash $newExe.FullName).Hash

if ($Kind -eq 'script') {
  $dir = Join-Path $env:LOCALAPPDATA 'Programs\OpenDTF'
  $script = Join-Path $tmp 'install-prev.ps1'
  Invoke-RestMethod "https://github.com/$repo/releases/download/$prev/install.ps1" -OutFile $script
  powershell.exe -NoProfile -ExecutionPolicy Bypass -File $script -AcceptDisclaimer -NoDriver -DesignOnly -NoLaunch -InstallDir $dir
  if ($LASTEXITCODE) { throw "the previous install.ps1 exited $LASTEXITCODE" }
} else {
  gh release download $prev -R $repo -D $tmp -p '*windows-x86_64-setup.exe'
  if ($LASTEXITCODE) { throw "couldn't download the $prev installer" }
  $setup = Get-ChildItem $tmp -Filter '*setup.exe' | Select-Object -First 1
  $p = Start-Process $setup.FullName -ArgumentList '/VERYSILENT','/SUPPRESSMSGBOXES','/NORESTART','/TASKS=""' -PassThru -Wait
  if ($p.ExitCode) { throw "the previous setup exited $($p.ExitCode)" }
  $dir = Join-Path $env:ProgramFiles 'OpenDTF'
}
$exe = Join-Path $dir 'OpenDTF.exe'
if (-not (Test-Path $exe)) { throw "no OpenDTF.exe in $dir" }
if ((Get-FileHash $exe).Hash -eq $want) { throw 'the previous release is already this build' }

# Started from its own folder, as the old shortcuts did.
$app = Start-Process $exe -WorkingDirectory $dir -PassThru
$updates = Join-Path $env:LOCALAPPDATA 'OpenDTF\updates'
$ready = $false
for ($i = 0; $i -lt 120 -and -not $ready; $i++) {
  Start-Sleep 5
  if ($app.HasExited) { throw "OpenDTF exited early ($($app.ExitCode))" }
  Get-ChildItem $updates -Recurse -File -ErrorAction SilentlyContinue | ForEach-Object {
    $h = $sums[$_.Name]
    if ($h -and $_.Length -gt 0 -and (Get-FileHash $_.FullName).Hash -eq $h) { $ready = $true }
  }
}
if (-not $ready) { throw "the update wasn't downloaded within 10 minutes" }
Write-Host 'downloaded and checksummed; letting OpenDTF verify it, then closing it'
Start-Sleep 20
[void]$app.CloseMainWindow()
if (-not $app.WaitForExit(60000)) { throw "OpenDTF didn't close" }

# The helper waits for the app, then installs this release.
$ok = $false
for ($i = 0; $i -lt 60 -and -not $ok; $i++) {
  Start-Sleep 5
  if ((Test-Path $exe) -and (Get-FileHash $exe -ErrorAction SilentlyContinue).Hash -eq $want) { $ok = $true }
}
if (-not $ok) { throw "the installed OpenDTF.exe is not $new after 5 minutes" }
Write-Host "update $prev -> $new ($Kind): OK"
