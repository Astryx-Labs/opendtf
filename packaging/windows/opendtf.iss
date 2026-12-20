; Inno Setup script for the OpenDTF Windows installer.
; Built by packaging/windows/build.ps1, which passes:
;   /DAppVersion=<x.y.z>  /DStage=<folder with the files>  /DOutDir=<output folder>
; Installs for all users and asks for administrator rights once: Windows
; needs them to install the printer's USB driver (WinUSB, through libwdi's
; wdi-simple, the library behind Zadig), which the installer does by default.

#ifndef AppVersion
  #error AppVersion is required
#endif

[Setup]
AppId={{6B1E7C1A-3F4D-4E0B-9C55-0D7F5EEDB1E5}
AppName=OpenDTF
#ifndef ShownVersion
  #define ShownVersion AppVersion
#endif
AppVersion={#ShownVersion}
AppVerName=OpenDTF {#ShownVersion}
AppPublisher=The OpenDTF contributors
AppPublisherURL=https://github.com/Astryx-Labs/opendtf
AppSupportURL=https://github.com/Astryx-Labs/opendtf/issues
AppUpdatesURL=https://github.com/Astryx-Labs/opendtf/releases
DefaultDirName={autopf}\OpenDTF
DefaultGroupName=OpenDTF
DisableProgramGroupPage=yes
PrivilegesRequired=admin
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
; The license page: the disclaimer first, then the Apache License. The user
; must accept it to install.
LicenseFile={#Stage}\LICENSE-AND-DISCLAIMER.txt
; What the driver step does and how to redo it, shown after the install.
InfoAfterFile={#Stage}\README.txt
SetupIconFile={#Stage}\OpenDTF.ico
UninstallDisplayIcon={app}\OpenDTF.exe
OutputDir={#OutDir}
OutputBaseFilename=OpenDTF-{#AppVersion}-windows-x86_64-setup
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
#ifexist Stage + "\driver\wdi-simple.exe"
Name: "usbdriver"; Description: "Switch the printer to OpenDTF's USB driver (WinUSB, needed to print; Colorbox can't print until you switch back in OpenDTF Preferences)"; GroupDescription: "Printer:"
#endif
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#Stage}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs

[Icons]
Name: "{autoprograms}\OpenDTF"; Filename: "{app}\OpenDTF.exe"; IconFilename: "{app}\OpenDTF.ico"
Name: "{autoprograms}\OpenDTF README"; Filename: "{app}\README.txt"
#ifexist Stage + "\driver\wdi-simple.exe"
Name: "{autoprograms}\Install OpenDTF printer driver"; Filename: "{sys}\WindowsPowerShell\v1.0\powershell.exe"; Parameters: "-NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File ""{app}\driver\install-driver.ps1"""; WorkingDir: "{app}\driver"; IconFilename: "{app}\OpenDTF.ico"; Comment: "Install the printer's WinUSB driver (asks for administrator rights)"
Name: "{autoprograms}\Switch printer back to Lancelot driver"; Filename: "{sys}\WindowsPowerShell\v1.0\powershell.exe"; Parameters: "-NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File ""{app}\driver\restore-vendor-driver.ps1"""; WorkingDir: "{app}\driver"; IconFilename: "{app}\OpenDTF.ico"; Comment: "Give the printer back to the Lancelot driver so Colorbox can print (asks for administrator rights)"
#endif
Name: "{autodesktop}\OpenDTF"; Filename: "{app}\OpenDTF.exe"; IconFilename: "{app}\OpenDTF.ico"; Tasks: desktopicon

[Run]
; The printer's USB driver: switches a plugged-in printer to WinUSB, also from
; the Lancelot driver (Colorbox then can't print until you switch back:
; OpenDTF Preferences > Printer, or the Start menu entry), or pre-installs it
; for when the printer is connected.
#ifexist Stage + "\driver\wdi-simple.exe"
; Run through install-driver.ps1 (setup is already elevated): it offers to close
; Colorbox first (its driver keeps the printer busy, and the switch then only
; stages the driver), removes old OpenDTF driver packages, and checks that the
; printer really switched, saying so in a message.
Filename: "{sys}\WindowsPowerShell\v1.0\powershell.exe"; Parameters: "-NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File ""{app}\driver\install-driver.ps1"""; WorkingDir: "{app}\driver"; StatusMsg: "Installing the printer's USB driver (this can take a minute)..."; Flags: runhidden waituntilterminated; Tasks: usbdriver
#endif
Filename: "{app}\OpenDTF.exe"; Description: "{cm:LaunchProgram,OpenDTF}"; Flags: nowait postinstall skipifsilent
