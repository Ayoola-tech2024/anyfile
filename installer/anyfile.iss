[Setup]
AppName=Anyfile
AppVersion=0.1.0
AppPublisher=Anyfile
DefaultDirName={autopf}\Anyfile
DefaultGroupName=Anyfile
OutputDir=..\dist
OutputBaseFilename=Anyfile-Setup
Compression=lzma2
SolidCompression=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=lowest

[Files]
Source: "..\dist\anyfile.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\dist\anyfile-daemon.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\dist\anyfile-ui.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\dist\README.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\Anyfile"; Filename: "{app}\anyfile-ui.exe"
Name: "{group}\Uninstall Anyfile"; Filename: "{uninstallexe}"

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "AnyfileDaemon"; ValueData: """{app}\anyfile-daemon.exe"" --watch ""%USERPROFILE%\Documents"" --watch ""%USERPROFILE%\Downloads"""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "AnyfileHotkey"; ValueData: """{app}\anyfile-ui.exe"" --listen-hotkey"; Flags: uninsdeletevalue

[Run]
Filename: "{app}\anyfile-daemon.exe"; Parameters: "--watch ""%USERPROFILE%\Documents"" --watch ""%USERPROFILE%\Downloads"""; Flags: nowait runhidden
Filename: "{app}\anyfile-ui.exe"; Parameters: "--listen-hotkey"; Flags: nowait runhidden
