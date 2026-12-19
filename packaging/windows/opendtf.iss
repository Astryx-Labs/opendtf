; Inno Setup script for the OpenDTF Windows installer.
; Built by packaging/windows/build.ps1, which passes:
;   /DAppVersion=<x.y.z>  /DStage=<folder with the files>  /DOutDir=<output folder>
; Per-user install by default (no administrator prompt); "Install for all
; users" is offered when the user has admin rights.

#ifndef AppVersion
  #error AppVersion is required
#endif

[Setup]
AppId={{6B1E7C1A-3F4D-4E0B-9C55-0D7F5EEDB1E5}
AppName=OpenDTF
AppVersion={#AppVersion}
AppVerName=OpenDTF {#AppVersion}
AppPublisher=The OpenDTF contributors
AppPublisherURL=https://github.com/Astryx-Labs/opendtf
AppSupportURL=https://github.com/Astryx-Labs/opendtf/issues
AppUpdatesURL=https://github.com/Astryx-Labs/opendtf/releases
DefaultDirName={autopf}\OpenDTF
DefaultGroupName=OpenDTF
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
; The license page: the disclaimer first, then the Apache License. The user
; must accept it to install.
LicenseFile={#Stage}\LICENSE-AND-DISCLAIMER.txt
; WinUSB driver steps, shown after the install.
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
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#Stage}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs

[Icons]
Name: "{autoprograms}\OpenDTF"; Filename: "{app}\OpenDTF.exe"; IconFilename: "{app}\OpenDTF.ico"
Name: "{autoprograms}\OpenDTF README"; Filename: "{app}\README.txt"
Name: "{autodesktop}\OpenDTF"; Filename: "{app}\OpenDTF.exe"; IconFilename: "{app}\OpenDTF.ico"; Tasks: desktopicon

[Run]
Filename: "{app}\OpenDTF.exe"; Description: "{cm:LaunchProgram,OpenDTF}"; Flags: nowait postinstall skipifsilent
