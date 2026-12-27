#ifndef MyAppVersion
  #define MyAppVersion "1.0.1"
#endif

#ifndef ReleaseDir
  #define ReleaseDir "..\target\x86_64-pc-windows-msvc\release"
#endif

[Setup]
AppId={{7B5BF510-4D39-4E88-9C52-4F90E6A2C1D8}
AppName=StremioRS
AppVersion={#MyAppVersion}
AppPublisher=Guusje439
AppPublisherURL=https://github.com/Guusje439/StremioRS
AppSupportURL=https://github.com/Guusje439/StremioRS/issues
AppUpdatesURL=https://github.com/Guusje439/StremioRS/releases
DefaultDirName={autopf}\StremioRS
DefaultGroupName=StremioRS
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog commandline
OutputDir=..\artifacts
OutputBaseFilename=StremioRS-{#MyAppVersion}-x64-setup
SetupIconFile=assets\AppIcon.ico
UninstallDisplayIcon={app}\stremio-winui.exe
UninstallDisplayName=StremioRS
Compression=lzma2/normal
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes
RestartApplications=no
LicenseFile=..\LICENSE

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#ReleaseDir}\stremio-winui.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#ReleaseDir}\Microsoft.WindowsAppRuntime.Bootstrap.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#ReleaseDir}\libmpv-2.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "assets\*"; DestDir: "{app}\Assets"; Flags: ignoreversion recursesubdirs createallsubdirs
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\StremioRS"; Filename: "{app}\stremio-winui.exe"
Name: "{autodesktop}\StremioRS"; Filename: "{app}\stremio-winui.exe"; Tasks: desktopicon

[Registry]
Root: HKA; Subkey: "Software\Classes\stremio"; ValueType: string; ValueName: ""; ValueData: "URL:StremioRS Link"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\stremio"; ValueType: string; ValueName: "URL Protocol"; ValueData: ""
Root: HKA; Subkey: "Software\Classes\stremio\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\stremio-winui.exe,0"
Root: HKA; Subkey: "Software\Classes\stremio\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\stremio-winui.exe"" ""%1"""

[Run]
Filename: "{app}\stremio-winui.exe"; Description: "{cm:LaunchProgram,StremioRS}"; Flags: nowait postinstall skipifsilent
