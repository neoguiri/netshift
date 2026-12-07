; Installeur Windows de NetShift (Inno Setup 6)
; Compilation :  iscc /DAppVersion=2.0.0 installer\netshift.iss
; Prérequis : dist\NetShift-x64.exe (et dist\NetShift-arm64.exe pour Windows ARM), voir build.bat

#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif

[Setup]
; même AppId que la version Python : l'installation 2.x remplace la 1.x
AppId={{F84E7B65-27E7-4166-B6C0-79E599D4EAB9}
AppName=NetShift
AppVersion={#AppVersion}
AppVerName=NetShift {#AppVersion}
AppPublisher=neoguiri
AppPublisherURL=https://github.com/neoguiri/netshift
AppSupportURL=https://github.com/neoguiri/netshift/issues
AppUpdatesURL=https://github.com/neoguiri/netshift/releases
VersionInfoVersion={#AppVersion}
DefaultDirName={autopf}\NetShift
DefaultGroupName=NetShift
DisableProgramGroupPage=yes
PrivilegesRequired=admin
ArchitecturesAllowed=x64compatible or arm64
ArchitecturesInstallIn64BitMode=x64compatible or arm64
OutputDir=..\dist
OutputBaseFilename=NetShift-Setup-{#AppVersion}
SetupIconFile=..\assets\netshift.ico
UninstallDisplayIcon={app}\NetShift.exe
UninstallDisplayName=NetShift
LicenseFile=..\LICENSE
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
CloseApplications=yes

[Languages]
Name: "french"; MessagesFile: "compiler:Languages\French.isl"
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"

[Files]
#if FileExists(AddBackslash(SourcePath) + "..\dist\NetShift-arm64.exe")
Source: "..\dist\NetShift-arm64.exe"; DestDir: "{app}"; DestName: "NetShift.exe"; Check: IsArm64; Flags: ignoreversion
Source: "..\dist\NetShift-x64.exe"; DestDir: "{app}"; DestName: "NetShift.exe"; Check: not IsArm64; Flags: ignoreversion
#else
Source: "..\dist\NetShift-x64.exe"; DestDir: "{app}"; DestName: "NetShift.exe"; Flags: ignoreversion
#endif
Source: "..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\NetShift"; Filename: "{app}\NetShift.exe"
Name: "{autodesktop}\NetShift"; Filename: "{app}\NetShift.exe"; Tasks: desktopicon

[Run]
; l'application demande elle-même l'élévation (UAC) au démarrage
Filename: "{app}\NetShift.exe"; Description: "{cm:LaunchProgram,NetShift}"; Flags: nowait postinstall skipifsilent shellexec

; Les presets, l'historique et les réglages (%APPDATA%\NetShift) sont conservés à la désinstallation.
