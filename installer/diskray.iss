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
Name: "ptbr"; MessagesFile: "compiler:Languages\BrazilianPortuguese.isl"
Name: "ja"; MessagesFile: "compiler:Languages\Japanese.isl"
Name: "ru"; MessagesFile: "compiler:Languages\Russian.isl"

[CustomMessages]
fr.ScanWith=Analyser avec diskray
en.ScanWith=Scan with diskray
es.ScanWith=Analizar con diskray
de.ScanWith=Mit diskray analysieren
ptbr.ScanWith=Analisar com o diskray
ja.ScanWith=diskray でスキャン
ru.ScanWith=Анализировать в diskray
fr.ExplorerMenu=Ajouter « Analyser avec diskray » au clic droit de l'Explorateur
en.ExplorerMenu=Add "Scan with diskray" to the Explorer right-click menu
es.ExplorerMenu=Añadir «Analizar con diskray» al menú contextual del Explorador
de.ExplorerMenu=„Mit diskray analysieren“ zum Kontextmenü des Explorers hinzufügen
ptbr.ExplorerMenu=Adicionar "Analisar com o diskray" ao menu de contexto do Explorador de Arquivos
ja.ExplorerMenu=エクスプローラーの右クリック メニューに「diskray でスキャン」を追加する
ru.ExplorerMenu=Добавить «Анализировать в diskray» в контекстное меню Проводника

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "explorermenu"; Description: "{cm:ExplorerMenu}"

; Right-click on a folder, on the background of an open folder, and on a drive (per user, no admin).
; On Windows 11 the entry is under "Show more options". %V is the folder or drive path.
[Registry]
Root: HKA; Subkey: "Software\Classes\Directory\shell\diskray"; ValueType: string; ValueName: ""; ValueData: "{cm:ScanWith}"; Flags: uninsdeletekey; Tasks: explorermenu
Root: HKA; Subkey: "Software\Classes\Directory\shell\diskray"; ValueType: string; ValueName: "Icon"; ValueData: "{app}\diskray.exe"; Tasks: explorermenu
Root: HKA; Subkey: "Software\Classes\Directory\shell\diskray\command"; ValueType: string; ValueName: ""; ValueData: """{app}\diskray.exe"" ""%V"""; Tasks: explorermenu
Root: HKA; Subkey: "Software\Classes\Directory\Background\shell\diskray"; ValueType: string; ValueName: ""; ValueData: "{cm:ScanWith}"; Flags: uninsdeletekey; Tasks: explorermenu
Root: HKA; Subkey: "Software\Classes\Directory\Background\shell\diskray"; ValueType: string; ValueName: "Icon"; ValueData: "{app}\diskray.exe"; Tasks: explorermenu
Root: HKA; Subkey: "Software\Classes\Directory\Background\shell\diskray\command"; ValueType: string; ValueName: ""; ValueData: """{app}\diskray.exe"" ""%V"""; Tasks: explorermenu
Root: HKA; Subkey: "Software\Classes\Drive\shell\diskray"; ValueType: string; ValueName: ""; ValueData: "{cm:ScanWith}"; Flags: uninsdeletekey; Tasks: explorermenu
Root: HKA; Subkey: "Software\Classes\Drive\shell\diskray"; ValueType: string; ValueName: "Icon"; ValueData: "{app}\diskray.exe"; Tasks: explorermenu
Root: HKA; Subkey: "Software\Classes\Drive\shell\diskray\command"; ValueType: string; ValueName: ""; ValueData: """{app}\diskray.exe"" ""%V"""; Tasks: explorermenu

[Files]
Source: "{#SourceDir}\diskray.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\diskray-cli.exe"; DestDir: "{app}"; Flags: ignoreversion

[UninstallDelete]
; Analyses enregistrées (arbres compressés, une douzaine de Mo par lecteur).
Type: filesandordirs; Name: "{localappdata}\diskray\scans"

[Icons]
Name: "{autoprograms}\diskray"; Filename: "{app}\diskray.exe"
Name: "{autodesktop}\diskray"; Filename: "{app}\diskray.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\diskray.exe"; Description: "{cm:LaunchProgram,diskray}"; Flags: nowait postinstall skipifsilent
