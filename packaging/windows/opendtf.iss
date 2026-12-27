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
; The license page: the disclaimer first, then the GNU AGPL v3. The user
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
; Checked by default. Unchecked on a new install, OpenDTF starts in design
; and export only mode (no printer menus, never opens USB); see [Code].
; The two subtasks (radio buttons) say which printer: both use the same
; driver; the app starts with that printer model.
Name: "usbdriver"; Description: "I print on a Lancelot M1630 or M1630 Pro from this PC: install its USB driver (WinUSB; Colorbox can't print until you switch back in OpenDTF Settings)"; GroupDescription: "Printer (leave this off if you only design and export files):"
Name: "usbdriver\pro"; Description: "M1630 Pro"; Flags: exclusive
Name: "usbdriver\m1630"; Description: "M1630 (beta)"; Flags: exclusive unchecked
#endif
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#Stage}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs

[Icons]
Name: "{autoprograms}\OpenDTF"; Filename: "{app}\OpenDTF.exe"; WorkingDir: "{%USERPROFILE}"; IconFilename: "{app}\OpenDTF.ico"
Name: "{autoprograms}\OpenDTF README"; Filename: "{app}\README.txt"
#ifexist Stage + "\driver\wdi-simple.exe"
Name: "{autoprograms}\Install OpenDTF printer driver"; Filename: "{sys}\WindowsPowerShell\v1.0\powershell.exe"; Parameters: "-NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File ""{app}\driver\install-driver.ps1"""; WorkingDir: "{app}\driver"; IconFilename: "{app}\OpenDTF.ico"; Comment: "Install the printer's WinUSB driver (asks for administrator rights)"
Name: "{autoprograms}\Switch printer back to Lancelot driver"; Filename: "{sys}\WindowsPowerShell\v1.0\powershell.exe"; Parameters: "-NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File ""{app}\driver\restore-vendor-driver.ps1"""; WorkingDir: "{app}\driver"; IconFilename: "{app}\OpenDTF.ico"; Comment: "Give the printer back to the Lancelot driver so Colorbox can print (asks for administrator rights)"
#endif
Name: "{autodesktop}\OpenDTF"; Filename: "{app}\OpenDTF.exe"; WorkingDir: "{%USERPROFILE}"; IconFilename: "{app}\OpenDTF.ico"; Tasks: desktopicon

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

[Code]
// The printer question for the app's first launch: a new install (no
// preferences yet) gets {userappdata}\OpenDTF\first-run.json saying
// whether you print on an M1630 or M1630 Pro from this PC (the usbdriver
// task) and which one (its subtasks), so the app starts with the printer
// tools on or off and the printer model set, without asking. The app
// reads it once and removes it; it ignores it when OpenDTF was used before,
// and an upgrade (preferences.json already there) never gets one, so an
// existing setting never changes. The driver itself is installed by [Run].
procedure CurStepChanged(CurStep: TSetupStep);
var
  Dir, Answer, Model: String;
begin
  if CurStep <> ssPostInstall then
    Exit;
#ifexist Stage + "\driver\wdi-simple.exe"
  Dir := ExpandConstant('{userappdata}\OpenDTF');
  if FileExists(Dir + '\preferences.json') then
    Exit;
  Model := '';
  if WizardIsTaskSelected('usbdriver') then
  begin
    Answer := 'true';
    if WizardIsTaskSelected('usbdriver\m1630') then
      Model := ', "printer_model": "m1630"'
    else if WizardIsTaskSelected('usbdriver\pro') then
      Model := ', "printer_model": "m1630-pro"';
  end
  else
    Answer := 'false';
  ForceDirectories(Dir);
  SaveStringToFile(Dir + '\first-run.json', '{"printer_tools": ' + Answer + Model + '}', False);
#endif
end;

#ifexist Stage + "\driver\wdi-simple.exe"
// Uninstalling: offer to give the printer back to the Lancelot driver, so
// Colorbox can print again (Yes is the default, and what a silent uninstall
// does). Only uninstalling runs this: an update installs over OpenDTF
// (setup /VERYSILENT) and never uninstalls, so it never changes the driver.
// restore-vendor-driver.ps1 switches back by deleting OpenDTF's own driver
// package (opendtf_printer.inf), never the Lancelot (CYUSB3) one, and logs to
// %ProgramData%\OpenDTF\restore-vendor-driver.log.
var
  DriverKept: Boolean;
  DriverNote: String;

function RunRestoreScript(Args: String; var Code: Integer): Boolean;
begin
  Result := Exec(ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe'),
    '-NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File "' +
    ExpandConstant('{app}\driver\restore-vendor-driver.ps1') + '" ' + Args,
    ExpandConstant('{app}\driver'), SW_HIDE, ewWaitUntilTerminated, Code);
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Code, Answer: Integer;
  ResultFile: String;
  Output: AnsiString;
begin
  // usUninstall: before any file is removed, so the script is still there.
  if CurUninstallStep = usUninstall then
  begin
    if not FileExists(ExpandConstant('{app}\driver\restore-vendor-driver.ps1')) then
      Exit;
    // Nothing to switch back: OpenDTF's driver isn't installed and the
    // printer isn't on WinUSB (exit 10 means there is).
    if not RunRestoreScript('-Check', Code) or (Code <> 10) then
      Exit;
    if UninstallSilent then
      Answer := IDYES
    else
      Answer := MsgBox('Switch the printer back to the Lancelot driver so Colorbox can use it?' + #13#10#13#10 +
        'OpenDTF''s printer driver is installed. Yes removes it, and Windows gives the printer back to ' +
        'the Lancelot driver. No leaves the printer on OpenDTF''s driver.',
        mbConfirmation, MB_YESNO or MB_DEFBUTTON1);
    if Answer = IDYES then
    begin
      ResultFile := ExpandConstant('{tmp}\restore-vendor-driver.txt');
      DeleteFile(ResultFile);
      RunRestoreScript('-Quiet -ResultFile "' + ResultFile + '"', Code);
      if Code <> 0 then
      begin
        DriverKept := True;
        if not LoadStringFromFile(ResultFile, Output) then
          Output := '';
        DriverNote := 'The printer couldn''t be switched back to the Lancelot driver (code ' +
          IntToStr(Code) + '). ' + Trim(String(Output));
      end;
    end
    else
    begin
      DriverKept := True;
      DriverNote := 'The printer still uses OpenDTF''s driver, so Colorbox can''t print. To give it ' +
        'back to the Lancelot driver, reinstall OpenDTF and use Preferences > Printer > Connection > ' +
        'Switch back to Lancelot, or run driver\restore-vendor-driver.ps1 from the OpenDTF Windows zip.';
    end;
  end;
  // The last thing the uninstall says.
  if (CurUninstallStep = usPostUninstall) and DriverKept and not UninstallSilent then
    MsgBox(DriverNote, mbInformation, MB_OK);
end;
#endif
