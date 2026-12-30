# Set up the printer (USB 04B4:00F1) for OpenDTF: Windows' own WinUSB
# driver, on the USB port it's plugged into now. A thin wrapper around
# OpenDTF's own driver helper, kept at this path for the docs page
# (opendtf.dev/docs/windows-driver) and the Start menu:
#
#   OpenDTF.exe --driver-helper install --message
#
# The helper asks for administrator rights once, checks that Colorbox isn't
# holding the printer, sets the driver, checks which driver the printer then
# uses and says what happened. Logged to %ProgramData%\OpenDTF\driver.log.
# To switch back to the Lancelot driver (Colorbox): restore-vendor-driver.ps1.
#
#   powershell -ExecutionPolicy Bypass -File install-driver.ps1 [-Quiet] [-ResultFile <path>] [-ThisPortOnly]
#
# Exit codes (the helper's): 0 the printer uses OpenDTF's driver, 2 set but
# the printer didn't switch, 3 Colorbox is running (nothing changed), 4 the
# printer isn't plugged in, 5 -ThisPortOnly without a printer, 6 an error
# (the message says which), 7 OpenDTF.exe isn't next to this folder, 1223
# Windows didn't get administrator rights.
param([switch]$Quiet, [string]$ResultFile = '', [switch]$ThisPortOnly)
$exe = Join-Path (Split-Path -Parent $PSScriptRoot) 'OpenDTF.exe'
if (-not (Test-Path -LiteralPath $exe)) {
    $msg = "OpenDTF.exe isn't next to the driver folder ($exe). Reinstall OpenDTF, then try again."
    if ($Quiet) { [Console]::Error.WriteLine($msg) } else {
        Add-Type -AssemblyName PresentationFramework
        [System.Windows.MessageBox]::Show($msg, 'OpenDTF', 'OK', 'Warning') | Out-Null
    }
    exit 7
}
$a = @('--driver-helper', 'install')
if ($ThisPortOnly) { $a += '--this-port' }
if ($ResultFile) { $a += @('--result', "`"$ResultFile`"") }
if (-not $Quiet) { $a += '--message' }
$p = Start-Process -FilePath $exe -ArgumentList $a -Wait -PassThru
exit $p.ExitCode
