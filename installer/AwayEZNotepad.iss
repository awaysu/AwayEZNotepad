; AwayEZNotepad installer (Inno Setup 6).
; Built by scripts/package-windows.ps1, which passes the version and folders:
;   ISCC /DMyAppVersion=2.0.0 /DMyFileVersion=2.0.0.0 /DSourceDir=<staged files> /DOutputDir=<dist> AwayEZNotepad.iss
; Per-user install (no administrator rights, no UAC): {localappdata}\Programs\AwayEZNotepad.
; Uninstalling never deletes notes or settings (%AppData%\AwayEZNotepad, or the Notepad
; folder chosen in Settings).

#ifndef MyAppVersion
  #error Pass /DMyAppVersion=<version> (scripts/package-windows.ps1 does)
#endif
#ifndef MyFileVersion
  #define MyFileVersion "0.0.0.0"
#endif
#ifndef SourceDir
  #error Pass /DSourceDir=<folder with the staged files>
#endif
#ifndef OutputDir
  #define OutputDir "Output"
#endif

#define MyAppName "AwayEZNotepad"
#define MyAppPublisher "Awaysu"
#define MyAppURL "https://www.awaysu.cc/software/awayeznotepad"
#define MyAppExeName "AwayEZNotepad.exe"

[Setup]
AppId={{5C0B7E2A-91D4-4C61-A7E3-AWEZNOTE0200}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppName} {#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppPublisherURL={#MyAppURL}
AppSupportURL={#MyAppURL}
AppCopyright=Copyright (c) 2026 Chih-Wei Su (Awaysu)
VersionInfoVersion={#MyFileVersion}
VersionInfoProductName={#MyAppName}
VersionInfoCompany={#MyAppPublisher}
VersionInfoDescription={#MyAppName} Setup
DefaultDirName={autopf}\AwayEZNotepad
DefaultGroupName={#MyAppName}
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
OutputDir={#OutputDir}
OutputBaseFilename=AwayEZNotepad-Setup-v{#MyAppVersion}
SetupIconFile=..\assets\icon.ico
UninstallDisplayIcon={app}\{#MyAppExeName}
UninstallDisplayName={#MyAppName} {#MyAppVersion}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
CloseApplications=yes

[Languages]
; Chinese: the official Inno Setup translations, kept here with a UTF-8 BOM so ISCC reads
; them as UTF-8 whatever the build machine's code page.
Name: "chinesetraditional"; MessagesFile: "ChineseTraditional.isl"
Name: "chinesesimplified"; MessagesFile: "ChineseSimplified.isl"
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#SourceDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; Tasks: desktopicon

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "{cm:LaunchProgram,{#StringChange(MyAppName, '&', '&&')}}"; Flags: nowait postinstall skipifsilent
