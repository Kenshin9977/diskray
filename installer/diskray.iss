; diskray's Windows installer (Inno Setup 6): diskray.exe and diskray-cli.exe, installed per user
; ({autopf} under PrivilegesRequired=lowest is %LocalAppData%\Programs), no administrator rights.
;
; Built by .github/workflows/build.yml on a v* tag, after the exes are signed:
;   ISCC.exe /DAppVersion=<version> /DSourceDir=<folder of the exes> /O<out dir> diskray.iss

#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
#ifndef SourceDir
  #define SourceDir "..\target\release"
#endif

[Setup]
; Never change AppId: it names the uninstall entry (diskray_is1).
AppId=diskray
AppName=diskray
AppVersion={#AppVersion}
AppVerName=diskray {#AppVersion}
AppPublisher=Kenshin9977
AppPublisherURL=https://github.com/Kenshin9977/diskray
AppSupportURL=https://github.com/Kenshin9977/diskray/issues
AppUpdatesURL=https://github.com/Kenshin9977/diskray/releases
DefaultDirName={autopf}\diskray
DefaultGroupName=diskray
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
UninstallDisplayIcon={app}\diskray.exe
UninstallDisplayName=diskray
OutputBaseFilename=diskray-{#AppVersion}-x64-setup
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
SetupIconFile=..\assets\diskray.ico
; a running diskray is closed (Restart Manager) before its files are replaced
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "fr"; MessagesFile: "compiler:Languages\French.isl"
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "es"; MessagesFile: "compiler:Languages\Spanish.isl"
Name: "de"; MessagesFile: "compiler:Languages\German.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#SourceDir}\diskray.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\diskray-cli.exe"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\diskray"; Filename: "{app}\diskray.exe"
Name: "{autodesktop}\diskray"; Filename: "{app}\diskray.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\diskray.exe"; Description: "{cm:LaunchProgram,diskray}"; Flags: nowait postinstall skipifsilent
