; Build: iscc /DVersion=1.2.3 /DExe=C:\path\talkwisp.exe packaging\windows\talkwisp.iss
#ifndef Version
  #error Version is not defined
#endif

[Setup]
AppId={{7B0E3E0C-6C5E-4F0B-9C59-7E1B8B2F5D31}
AppName=Talkwisp
AppVersion={#Version}
AppVerName=Talkwisp {#Version}
AppPublisher=Kwiasek
AppPublisherURL=https://github.com/Kwiasek/talkwisp
AppSupportURL=https://github.com/Kwiasek/talkwisp/issues
AppUpdatesURL=https://github.com/Kwiasek/talkwisp/releases
VersionInfoVersion={#Version}
; Installs for the current user, so neither setup nor updates need an administrator.
PrivilegesRequired=lowest
DefaultDirName={autopf}\Talkwisp
DisableProgramGroupPage=yes
DisableDirPage=auto
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
SetupIconFile=..\..\icons\icon.ico
UninstallDisplayIcon={app}\talkwisp.exe
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
CloseApplications=force
RestartApplications=no
OutputDir=..\..\dist
OutputBaseFilename=Talkwisp-{#Version}-setup

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "pl"; MessagesFile: "compiler:Languages\Polish.isl"
Name: "de"; MessagesFile: "compiler:Languages\German.isl"
Name: "fr"; MessagesFile: "compiler:Languages\French.isl"
Name: "es"; MessagesFile: "compiler:Languages\Spanish.isl"
Name: "uk"; MessagesFile: "compiler:Languages\Ukrainian.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked

[Files]
Source: "{#Exe}"; DestDir: "{app}"; DestName: "talkwisp.exe"; Flags: ignoreversion
Source: "..\..\LICENSE-MIT"; DestDir: "{app}"
Source: "..\..\LICENSE-APACHE"; DestDir: "{app}"
Source: "..\..\dist\THIRD-PARTY-LICENSES.html"; DestDir: "{app}"

[Icons]
; The identifier is the one the program gives its window, see src/taskbar.rs.
Name: "{autoprograms}\Talkwisp"; Filename: "{app}\talkwisp.exe"; AppUserModelID: "Kwiasek.Talkwisp"
Name: "{autodesktop}\Talkwisp"; Filename: "{app}\talkwisp.exe"; AppUserModelID: "Kwiasek.Talkwisp"; Tasks: desktopicon

[Registry]
; Written by the program when the user asks it to start with Windows, see src/autostart.rs.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: none; ValueName: "Talkwisp"; Flags: uninsdeletevalue dontcreatekey

[Run]
Filename: "{app}\talkwisp.exe"; Description: "{cm:LaunchProgram,Talkwisp}"; Flags: nowait postinstall skipifsilent
Filename: "{app}\talkwisp.exe"; Flags: nowait; Check: Relaunch

[Code]
// The program passes /RELAUNCH when it updates itself.
function Relaunch: Boolean;
var
  I: Integer;
begin
  Result := False;
  for I := 1 to ParamCount do
    if CompareText(ParamStr(I), '/RELAUNCH') = 0 then
      Result := True;
end;
