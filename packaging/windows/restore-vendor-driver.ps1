# Switch the printer (USB 04B4:00F1) back to the Lancelot driver (Cypress
# CyUSB3, installed with Colorbox), so Colorbox can print again. A thin
# wrapper around OpenDTF's own driver helper, kept at this path for the docs
# and the uninstallers of older versions:
#
#   OpenDTF.exe --driver-helper restore --message
#
# The helper asks for administrator rights once, puts the Lancelot driver
# back from Windows' driver store, deletes OpenDTF's old driver packages and
# says what happened. Logged to %ProgramData%\OpenDTF\driver.log. To switch
# to OpenDTF again: install-driver.ps1 (or OpenDTF Settings > Printers >
# M1630 > USB driver > Use with OpenDTF).
#
#   powershell -ExecutionPolicy Bypass -File restore-vendor-driver.ps1 [-Quiet] [-ResultFile <path>] [-ThisPortOnly]
#   powershell -ExecutionPolicy Bypass -File restore-vendor-driver.ps1 -Check
#
# Exit codes: 0 switched back (or nothing to do), 1 not switched (the
# message says why), 5 -ThisPortOnly without a printer, 7 OpenDTF.exe isn't
# next to this folder, 1223 Windows didn't get administrator rights. -Check
# (no administrator rights, changes nothing): 10 if there is something to
# switch back, else 0.
param([switch]$Quiet, [string]$ResultFile = '', [switch]$Check, [switch]$ThisPortOnly)
$exe = Join-Path (Split-Path -Parent $PSScriptRoot) 'OpenDTF.exe'
if (-not (Test-Path -LiteralPath $exe)) {
    $msg = "OpenDTF.exe isn't next to the driver folder ($exe). Reinstall OpenDTF, then try again."
    if ($Quiet -or $Check) { [Console]::Error.WriteLine($msg) } else {
        Add-Type -AssemblyName PresentationFramework
        [System.Windows.MessageBox]::Show($msg, 'OpenDTF', 'OK', 'Warning') | Out-Null
    }
    exit 7
}
if ($Check) { $a = @('--driver-helper', 'check') } else {
    $a = @('--driver-helper', 'restore')
    if ($ThisPortOnly) { $a += '--this-port' }
    if ($ResultFile) { $a += @('--result', "`"$ResultFile`"") }
    if (-not $Quiet) { $a += '--message' }
}
$p = Start-Process -FilePath $exe -ArgumentList $a -Wait -PassThru
exit $p.ExitCode
