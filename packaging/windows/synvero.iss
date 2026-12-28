; Synvero Windows Installer (Inno Setup 6)
; Built in CI via: iscc /DMyAppVersion=<version> packaging\windows\synvero.iss

#ifndef MyAppVersion
  #define MyAppVersion "0.9.11"
#endif

#define MyAppName "Synvero"
#define MyAppPublisher "Synvero Contributors"
#define MyAppURL "https://github.com/TomateMozzarella/Synvero"
#define MyAppExeName "synvero.exe"

[Setup]
AppId={{8F6E2C4A-4B19-4C7A-9E3D-7A1B5C9D2E6F}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppName} {#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppPublisherURL={#MyAppURL}
AppSupportURL={#MyAppURL}/issues
AppUpdatesURL={#MyAppURL}/releases
DefaultDirName={localappdata}\{#MyAppName}
DefaultGroupName={#MyAppName}
AllowNoIcons=yes
LicenseFile=..\..\LICENSE
PrivilegesRequired=lowest
OutputDir=..\..\dist-inno
OutputBaseFilename=Synvero_{#MyAppVersion}_x64-setup
SetupIconFile=..\..\apps\desktop\src-tauri\icons\icon.ico
UninstallDisplayIcon={app}\{#MyAppExeName}
UninstallDisplayName={#MyAppName}
WizardStyle=modern
WizardImageFile=inno-sidebar.bmp
WizardSmallImageFile=inno-small.bmp
WizardImageStretch=yes
Compression=lzma2/ultra64
SolidCompression=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
CloseApplications=yes
RestartApplications=no
ShowLanguageDialog=yes
LanguageDetectionMethod=none
DisableWelcomePage=yes
DisableDirPage=auto
DisableProgramGroupPage=yes
DisableReadyPage=yes
ChangesAssociations=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "german"; MessagesFile: "compiler:Languages\German.isl"

[CustomMessages]
english.AutostartTask=Start Background Daemon automatically on Windows login
german.AutostartTask=Hintergrund-Daemon beim Windows-Start automatisch starten
english.RemoveUserDataPrompt=Do you also want to delete Synvero application data (settings, sync jobs, database, and logs)?
german.RemoveUserDataPrompt=Möchtest du auch alle Synvero-Anwendungsdaten (Einstellungen, Sync-Aufträge, Datenbank & Logs) löschen?

[Tasks]
Name: "autostart"; Description: "{cm:AutostartTask}"; GroupDescription: "{cm:AdditionalIcons}"
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"

[Files]
Source: "..\..\target\release\synvero.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\target\release\synvero-daemon.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\target\release\synvero-cli.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "SynveroDaemon"; ValueData: """{app}\synvero-daemon.exe"""; Tasks: autostart; Flags: uninsdeletevalue

[Icons]
Name: "{group}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"
Name: "{group}\{cm:UninstallProgram,{#MyAppName}}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; Tasks: desktopicon

[Run]
; Interactive installation: checkbox enabled by default to launch Synvero.
Filename: "{app}\{#MyAppExeName}"; Description: "{cm:LaunchProgram,{#StringChange(MyAppName, '&', '&&')}}"; Flags: nowait postinstall skipifsilent
; Silent in-app upgrade (/VERYSILENT): automatically relaunch Synvero visibly.
Filename: "{app}\{#MyAppExeName}"; Flags: nowait postinstall skipifnotsilent

[UninstallDelete]
Type: files; Name: "{app}\uninstall.exe"

[Code]
procedure StopSynveroProcesses();
var
  ResultCode: Integer;
begin
  { Stop UI and background daemon cleanly without /T so the installer itself is never affected. }
  Exec('taskkill.exe', '/IM synvero.exe', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  Exec('taskkill.exe', '/IM synvero-daemon.exe', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  Sleep(500);
  Exec('taskkill.exe', '/F /IM synvero.exe', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  Exec('taskkill.exe', '/F /IM synvero-daemon.exe', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  Sleep(250);
end;

procedure CleanupLegacyNsisInstaller();
var
  LegacyDir: String;
  LegacyUninstaller: String;
  ResultCode: Integer;
begin
  { One-time migration from legacy Tauri NSIS installer so Synvero does not appear twice in Installed Apps. }
  { Passing _?=<dir> makes NSIS run synchronously without self-copying to TEMP, avoiding any file-copy race. }
  LegacyDir := ExpandConstant('{localappdata}\Synvero');
  LegacyUninstaller := LegacyDir + '\uninstall.exe';
  if FileExists(LegacyUninstaller) then
  begin
    Exec(LegacyUninstaller, '/S _?=' + LegacyDir, '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
    DeleteFile(LegacyUninstaller);
    Sleep(300);
  end;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  StopSynveroProcesses();
  CleanupLegacyNsisInstaller();
  Result := '';
end;

function InitializeUninstall(): Boolean;
begin
  StopSynveroProcesses();
  Result := True;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  PromptText: String;
begin
  if CurUninstallStep = usPostUninstall then
  begin
    { Clean up Windows autostart registry entries on uninstall. }
    RegDeleteValue(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Run', 'Synvero');
    RegDeleteValue(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Run', 'SynveroDaemon');

    if not UninstallSilent then
    begin
      PromptText := ExpandConstant('{cm:RemoveUserDataPrompt}');
      if MsgBox(PromptText, mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES then
      begin
        DelTree(ExpandConstant('{userappdata}\Synvero'), True, True, True);
        DelTree(ExpandConstant('{localappdata}\Synvero'), True, True, True);
        DelTree(ExpandConstant('{userappdata}\io.synvero.Synvero'), True, True, True);
        DelTree(ExpandConstant('{localappdata}\io.synvero.Synvero'), True, True, True);
      end;
    end;
  end;
end;
