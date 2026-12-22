; Clawdy installer (Inno Setup 6). Build:  ISCC.exe windows\installer\clawdy.iss
; Expects release binaries in windows\target\release (cargo build --release).
; Per-user install, no admin rights. Merges Claude Code hooks on install, removes them on uninstall.

#ifndef AppVersion
  #define AppVersion "0.2.0"
#endif

[Setup]
AppId={{6E3C2F7A-5B1D-4C8E-9A3F-C1A7D2E4B901}
AppName=Clawdy
AppVersion={#AppVersion}
AppVerName=Clawdy {#AppVersion}
VersionInfoVersion={#AppVersion}
VersionInfoProductName=Clawdy
VersionInfoProductVersion={#AppVersion}
VersionInfoDescription=Clawdy installer
VersionInfoCompany=Clawdy contributors
VersionInfoCopyright=MIT License, Clawdy contributors
AppPublisher=Clawdy contributors
AppPublisherURL=https://github.com/byun1u/clawdy
AppSupportURL=https://github.com/byun1u/clawdy/issues
DefaultDirName={localappdata}\Programs\Clawdy
DisableDirPage=yes
DisableProgramGroupPage=yes
DisableReadyPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.22000
OutputDir=Output
OutputBaseFilename=Clawdy-Setup-{#AppVersion}
SetupIconFile=..\..\shared\icons\clawdy.ico
UninstallDisplayIcon={app}\clawdy.ico
UninstallDisplayName=Clawdy
Compression=lzma2/ultra
SolidCompression=yes
WizardStyle=modern
CloseApplications=no
LicenseFile=..\..\LICENSE

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "uk"; MessagesFile: "compiler:Languages\Ukrainian.isl"

[CustomMessages]
en.Autostart=Start Clawdy when Windows starts
uk.Autostart=Запускати Clawdy разом із Windows
en.Launch=Start Clawdy now
uk.Launch=Запустити Clawdy зараз

[Tasks]
Name: "autostart"; Description: "{cm:Autostart}"

[Files]
Source: "..\target\release\clawdy.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\target\release\clawdy-hook.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\shared\icons\clawdy.ico"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion

[Icons]
; Start menu entry: start Clawdy again after "Quit".
Name: "{autoprograms}\Clawdy"; Filename: "{app}\clawdy.exe"; IconFilename: "{app}\clawdy.ico"

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "Clawdy"; ValueData: """{app}\clawdy.exe"""; Tasks: autostart; Flags: uninsdeletevalue

[Run]
; Merge Clawdy's hooks into ~/.claude/settings.json (the user's own hooks are kept, a backup is written).
Filename: "{app}\clawdy.exe"; Parameters: "--install-hooks"; Flags: runhidden waituntilterminated
Filename: "{app}\clawdy.exe"; Description: "{cm:Launch}"; Flags: nowait postinstall skipifsilent
; An automatic update (silent, /LAUNCH=1) starts the new version itself.
Filename: "{app}\clawdy.exe"; Flags: nowait; Check: LaunchAfterUpdate

[UninstallRun]
Filename: "{app}\clawdy.exe"; Parameters: "--uninstall-hooks"; Flags: runhidden waituntilterminated; RunOnceId: "RemoveClaudeHooks"

[Code]
function LaunchAfterUpdate(): Boolean;
begin
  Result := WizardSilent() and (ExpandConstant('{param:LAUNCH|0}') = '1');
end;

procedure StopClawdy();
var
  ResultCode: Integer;
begin
  { only this user's Clawdy (never another user's, nor another program's process tree) }
  Exec(ExpandConstant('{sys}\taskkill.exe'),
    '/F /FI "IMAGENAME eq clawdy.exe" /FI "USERNAME eq ' + GetUserNameString() + '"',
    '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  StopClawdy();
  Result := '';
end;

function InitializeUninstall(): Boolean;
begin
  StopClawdy();
  Result := True;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  { The app can turn autostart on itself (right-click menu), so always remove the value. }
  if CurUninstallStep = usPostUninstall then
    RegDeleteValue(HKEY_CURRENT_USER, 'Software\Microsoft\Windows\CurrentVersion\Run', 'Clawdy');
end;
