; Inno Setup 6 installer script for FlintSSH (Windows x86_64)
; Compiled in CI with ISCC.exe using /DAppVersion=<ver> /DSourceExe=<path> /DOutputDir=<dir>

#ifndef AppVersion
  #define AppVersion "0.1.2"
#endif

#ifndef SourceExe
  #define SourceExe "..\..\target\x86_64-pc-windows-msvc\release\flint-ssh.exe"
#endif

#ifndef OutputDir
  #define OutputDir "..\..\dist"
#endif

[Setup]
AppId={{B5F6C74D-7F3F-4F8B-B6A2-6D19C9B8A3F1}
AppName=FlintSSH
AppVersion={#AppVersion}
AppVerName=FlintSSH {#AppVersion}
AppPublisher=FlintSSH
AppPublisherURL=https://github.com/innboom/flint-ssh
AppSupportURL=https://github.com/innboom/flint-ssh/issues
AppUpdatesURL=https://github.com/innboom/flint-ssh/releases
DefaultDirName={autopf}\FlintSSH
DefaultGroupName=FlintSSH
DisableProgramGroupPage=yes
AllowNoIcons=yes
LicenseFile=..\..\LICENSE
OutputDir={#OutputDir}
OutputBaseFilename=flint-ssh-windows-x86_64-setup
SetupIconFile=..\..\icons\icon.ico
UninstallDisplayIcon={app}\flint-ssh.exe
UninstallDisplayName=FlintSSH
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
CloseApplications=force
CloseApplicationsFilter=flint-ssh.exe
RestartApplications=no
#if VER >= 0x06030000
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
#else
ArchitecturesAllowed=x64
ArchitecturesInstallIn64BitMode=x64
#endif

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"

[Files]
Source: "{#SourceExe}"; DestDir: "{app}"; DestName: "flint-ssh.exe"; Flags: ignoreversion
Source: "..\..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\README.zh-CN.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\FlintSSH"; Filename: "{app}\flint-ssh.exe"
Name: "{group}\{cm:UninstallProgram,FlintSSH}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\FlintSSH"; Filename: "{app}\flint-ssh.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\flint-ssh.exe"; Description: "{cm:LaunchProgram,FlintSSH}"; Flags: nowait postinstall skipifsilent runasoriginaluser
Filename: "{app}\flint-ssh.exe"; Description: "{cm:LaunchProgram,FlintSSH}"; Flags: nowait postinstall skipifnotsilent runasoriginaluser; Check: ShouldAutoStart

[Code]
function ShouldAutoStart(): Boolean;
var
  I: Integer;
begin
  Result := False;
  for I := 1 to ParamCount do
  begin
    if CompareText(ParamStr(I), '/AUTOSTART') = 0 then
    begin
      Result := True;
      Exit;
    end;
  end;
end;
