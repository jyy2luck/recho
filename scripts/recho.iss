[Setup]
AppId=io.github.jyy2luck.recho
AppName=Recho
AppVersion={#Version}
DefaultDirName={localappdata}\Programs\Recho
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.14393
SetupIconFile=..\desktop\assets\icons\recho.ico
UninstallDisplayIcon={app}\recho.exe
OutputDir=..\dist
OutputBaseFilename=recho-windows-{#Version}
ShowLanguageDialog=yes
LanguageDetectionMethod=uilanguage

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "chinesesimplified"; MessagesFile: "ChineseSimplified.isl"

[Files]
Source: "..\app\build\release\recho.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\app\build\release\licenses\*"; DestDir: "{app}\licenses"; Flags: recursesubdirs ignoreversion

[Icons]
Name: "{userprograms}\Recho"; Filename: "{app}\recho.exe"
