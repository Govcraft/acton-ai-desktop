; The Windows installer, made with Inno Setup.
; package.ps1 calls it with /DVersion, /DNumber, /DFiles and /DOut.
;
; It installs for the person who runs it, in their own folder, so it asks for
; no administrator.

[Setup]
; This names the app to Windows for good: a later version with the same one
; takes the place of the earlier. Never change it.
AppId={{19A6BFFF-D425-40C9-A802-BC2343BF0EA2}
AppName=Acton AI
AppVersion={#Version}
AppVerName=Acton AI {#Version}
AppPublisher=Govcraft
AppPublisherURL=https://github.com/Govcraft/acton-ai-desktop
AppSupportURL=https://github.com/Govcraft/acton-ai-desktop/issues
VersionInfoVersion={#Number}
DefaultDirName={autopf}\Acton AI
DisableProgramGroupPage=yes
DisableDirPage=auto
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
SetupIconFile=acton-ai-desktop.ico
UninstallDisplayIcon={app}\acton-ai-desktop.exe
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
OutputDir={#Out}
OutputBaseFilename=acton-ai-desktop-{#Version}-windows-x86_64-setup

[Tasks]
Name: desktopicon; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked

[Files]
Source: "{#Files}\*"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
; The ID is the one the app gives itself, so that its window and its
; notifications belong to this entry.
Name: "{autoprograms}\Acton AI"; Filename: "{app}\acton-ai-desktop.exe"; WorkingDir: "{%USERPROFILE}"; AppUserModelID: "acton-ai-desktop"
Name: "{autodesktop}\Acton AI"; Filename: "{app}\acton-ai-desktop.exe"; WorkingDir: "{%USERPROFILE}"; AppUserModelID: "acton-ai-desktop"; Tasks: desktopicon

[Run]
Filename: "{app}\acton-ai-desktop.exe"; WorkingDir: "{%USERPROFILE}"; Description: "{cm:LaunchProgram,Acton AI}"; Flags: nowait postinstall skipifsilent
