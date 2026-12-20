# Build the Windows release: an installer (Inno Setup) and a portable zip, each
# with OpenDTF.exe (the app), cli\opendtf.exe (the CLI), LICENSE, NOTICE, the
# disclaimer and a short README.
#
#   pwsh packaging/windows/build.ps1
#
# Output: target/release/windows/OpenDTF-<version>-windows-x86_64-setup.exe
#         target/release/windows/OpenDTF-<version>-windows-x86_64.zip
#         target/release/windows/install.ps1 (the one-line PowerShell installer)
# The installer needs Inno Setup 6 (ISCC.exe on PATH, in its default folder,
# or $env:ISCC); without it only the zip is built.
$ErrorActionPreference = 'Stop'
$root = Resolve-Path (Join-Path $PSScriptRoot '..\..')
Set-Location $root

$toolchain = if ($env:OPENDTF_TOOLCHAIN) { $env:OPENDTF_TOOLCHAIN } else { '1.99.1' }
$inWs = $false; $version = $null
foreach ($line in Get-Content Cargo.toml) {
    if ($line -match '^\[workspace\.package\]') { $inWs = $true; continue }
    if ($inWs -and $line -match '^\[') { break }
    if ($inWs -and $line -match '^version\s*=\s*"(.+)"') { $version = $Matches[1] }
}
if (-not $version) { throw 'no workspace version in Cargo.toml' }

Write-Host "==> cargo build --release $version"
cargo "+$toolchain" build --release -p opendtf-app -p opendtf-cli
if ($LASTEXITCODE -ne 0) { throw 'cargo build failed' }

$out = Join-Path $root 'target\release\windows'
$stage = Join-Path $out "OpenDTF-$version"
if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
New-Item -ItemType Directory -Force -Path $stage | Out-Null

Copy-Item target\release\opendtf-app.exe (Join-Path $stage 'OpenDTF.exe')
# The CLI goes in its own folder: Windows file names ignore case, so
# opendtf.exe next to OpenDTF.exe would replace the app.
$cli = Join-Path $stage 'cli'
New-Item -ItemType Directory -Force -Path $cli | Out-Null
Copy-Item target\release\opendtf.exe $cli
if ((Get-Item (Join-Path $stage 'OpenDTF.exe')).Length -ne (Get-Item target\release\opendtf-app.exe).Length) {
    throw 'OpenDTF.exe is not the app'
}
Copy-Item LICENSE, NOTICE $stage
Copy-Item packaging\windows\README-windows.txt (Join-Path $stage 'README.txt')
Copy-Item packaging\DISCLAIMER.txt $stage

# Microsoft's DirectX Shader Compiler beside OpenDTF.exe ($env:OPENDTF_DXC_DIR,
# the unzipped release): the UI then compiles its DirectX 12 shaders with DXC
# instead of the slow legacy FXC compiler. Its licenses go in licenses\dxc.
# Required in CI.
$dxc = $env:OPENDTF_DXC_DIR
if ($dxc -and (Test-Path $dxc)) {
    foreach ($f in 'dxcompiler.dll', 'dxil.dll') {
        $src = Join-Path $dxc "bin\x64\$f"
        if (-not (Test-Path $src)) { throw "$f not found in OPENDTF_DXC_DIR" }
        Copy-Item $src $stage
    }
    $lic = Join-Path $stage 'licenses\dxc'
    New-Item -ItemType Directory -Force -Path $lic | Out-Null
    foreach ($f in 'LICENSE-MS.txt', 'LICENSE-LLVM.txt', 'LICENCE-MIT.txt') {
        $src = Join-Path $dxc $f
        if (-not (Test-Path $src)) { throw "DXC license file $f not found" }
        Copy-Item $src $lic
    }
} elseif ($env:CI) {
    throw 'OPENDTF_DXC_DIR (the DirectX Shader Compiler) is required in CI'
} else {
    Write-Warning 'OPENDTF_DXC_DIR not set: the app will use the slower FXC shader compiler'
}

# The printer's USB driver installer: wdi-simple.exe built from libwdi
# ($env:OPENDTF_WDI_SIMPLE, with its checkout in $env:OPENDTF_LIBWDI_DIR; the
# release workflow builds both), the script that runs it, libwdi's licenses
# and a note. Required in CI.
$wdi = $env:OPENDTF_WDI_SIMPLE
if ($wdi -and (Test-Path $wdi)) {
    $drv = Join-Path $stage 'driver'
    New-Item -ItemType Directory -Force -Path $drv | Out-Null
    Copy-Item $wdi (Join-Path $drv 'wdi-simple.exe')
    Copy-Item packaging\windows\install-driver.ps1, packaging\windows\restore-vendor-driver.ps1, packaging\windows\README-driver.txt $drv
    foreach ($f in 'COPYING', 'COPYING-LGPL') {
        $src = Join-Path $env:OPENDTF_LIBWDI_DIR $f
        if (-not (Test-Path $src)) { throw "libwdi license file $f not found (OPENDTF_LIBWDI_DIR)" }
        Copy-Item $src $drv
    }
} elseif ($env:CI) {
    throw 'OPENDTF_WDI_SIMPLE (wdi-simple.exe from libwdi) is required in CI'
} else {
    Write-Warning 'OPENDTF_WDI_SIMPLE not set: no printer driver installer in this build'
}
# The installer's license page: the disclaimer, then the license.
Get-Content packaging\DISCLAIMER.txt, LICENSE |
    Set-Content -Encoding utf8 (Join-Path $stage 'LICENSE-AND-DISCLAIMER.txt')

# OpenDTF.ico from the icon PNGs (PNG-compressed entries, Windows Vista+).
$sizes = 16, 24, 32, 48, 64, 128, 256
$pngs = $sizes | ForEach-Object { ,[IO.File]::ReadAllBytes((Join-Path $root "packaging\icon\opendtf-$_.png")) }
$ico = New-Object IO.MemoryStream
$w = New-Object IO.BinaryWriter $ico
$w.Write([UInt16]0); $w.Write([UInt16]1); $w.Write([UInt16]$sizes.Count)
$offset = 6 + 16 * $sizes.Count
for ($i = 0; $i -lt $sizes.Count; $i++) {
    $d = if ($sizes[$i] -ge 256) { 0 } else { $sizes[$i] }
    $w.Write([byte]$d); $w.Write([byte]$d); $w.Write([byte]0); $w.Write([byte]0)
    $w.Write([UInt16]1); $w.Write([UInt16]32)
    $w.Write([UInt32]$pngs[$i].Length); $w.Write([UInt32]$offset)
    $offset += $pngs[$i].Length
}
foreach ($p in $pngs) { $w.Write($p) }
$w.Flush()
[IO.File]::WriteAllBytes((Join-Path $stage 'OpenDTF.ico'), $ico.ToArray())

$zip = Join-Path $out "OpenDTF-$version-windows-x86_64.zip"
if (Test-Path $zip) { Remove-Item -Force $zip }
Compress-Archive -Path $stage -DestinationPath $zip
Write-Host "zip: $zip"

# The one-line installer (install.ps1) for this release: it downloads the
# zip above from the release tagged $env:OPENDTF_RELEASE_TAG (v<version>).
$tag = if ($env:OPENDTF_RELEASE_TAG) { $env:OPENDTF_RELEASE_TAG } else { "v$version" }
(Get-Content -Raw packaging\windows\install.ps1).Replace('@VERSION@', $version).Replace('@TAG@', $tag) |
    Set-Content -Encoding utf8 (Join-Path $out 'install.ps1')
Write-Host "install script: $(Join-Path $out 'install.ps1') ($tag)"

$iscc = if ($env:ISCC) { $env:ISCC } else {
    $c = Get-Command iscc -ErrorAction SilentlyContinue
    if ($c) { $c.Source } else {
        @("${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe", "$env:ProgramFiles\Inno Setup 6\ISCC.exe") |
            Where-Object { Test-Path $_ } | Select-Object -First 1
    }
}
if ($iscc) {
    Write-Host "==> installer ($iscc)"
    # The version Windows shows (Settings > Apps): the release as tagged.
    $shown = if ($env:OPENDTF_BUILD_VERSION) { $env:OPENDTF_BUILD_VERSION.TrimStart('v') } else { $version }
    & $iscc /Q "/DAppVersion=$version" "/DShownVersion=$shown" "/DStage=$stage" "/DOutDir=$out" packaging\windows\opendtf.iss
    if ($LASTEXITCODE -ne 0) { throw 'Inno Setup failed' }
    Write-Host "installer: $(Join-Path $out "OpenDTF-$version-windows-x86_64-setup.exe")"
} elseif ($env:CI) {
    throw 'Inno Setup (ISCC.exe) not found'
} else {
    Write-Warning 'Inno Setup not found: built the zip only'
}
