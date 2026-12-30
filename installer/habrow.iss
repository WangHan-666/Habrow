; Habrow installer, an Inno Setup 6 script.
;
; It needs Inno Setup 6.3 or later, because it uses "x64compatible".
;
; Build from the repository root, after `cargo build --release`:
;
;     "C:\Program Files (x86)\Inno Setup 6\ISCC.exe" installer\habrow.iss
;
; The result is target\installer\habrow-<version>-setup.exe.
;
; Paths in this script are relative to the script's own folder.
;
; CODE SIGNING IS NOT CONFIGURED. Neither habrow.exe nor the installer made by this script is
; signed, and Windows SmartScreen warns about programs that are not signed. Signing must be added
; before any public distribution. To do so, configure a Sign Tool named "signtool" in the Inno
; Setup IDE (Tools > Configure Sign Tools) or give it to ISCC on the command line with
; /Ssigntool=<command>, and remove the semicolon in front of the SignTool line in [Setup].
; Inno Setup then signs the installer and the uninstaller it contains; habrow.exe itself has to
; be signed after `cargo build --release`, before this script is compiled.

#define AppName "Habrow"
#define AppExeName "Habrow.exe"

; The version is read from app\Cargo.toml, the file cargo reads, so that the installer cannot
; carry a version of its own. The variables are declared here, before the sub that fills them.
#define AppVersion "0.0.0"
#define FileHandle
#define FileLine
#define Rest
#define Quote
#define Value

#sub ReadVersionLine
  #define FileLine = FileRead(FileHandle)
  ; A line that starts with "version = " is the package version: version = "0.2.0".
  ; The dependency section has "version = " too, but inside braces, not at the start of a line.
  #if Pos("version = ", FileLine) == 1
    ; "version = " is 10 characters. What follows is a quote, the version, and a quote.
    #define Rest = Copy(FileLine, 11, 64)
    #define Quote = Copy(Rest, 1, 1)
    #define Value = Copy(Rest, 2, 64)
    #define AppVersion = Copy(Value, 1, Pos(Quote, Value) - 1)
  #endif
#endsub

; Reads the file line by line until the version is found or the file ends.
; Inno Setup closes the file by itself when the script has been preprocessed.
#for { FileHandle = FileOpen("..\app\Cargo.toml"); FileHandle && AppVersion == "0.0.0" && !FileEof(FileHandle); 0 } ReadVersionLine

#if AppVersion == "0.0.0"
  #error The version could not be read from app\Cargo.toml. Compile this script from a checkout of the repository.
#endif

[Setup]
; Because PrivilegesRequired is "lowest" below, {autopf} is the user's own Programs folder
; (%LOCALAPPDATA%\Programs), not the one all users share.
AppName={#AppName}
AppVersion={#AppVersion}
AppComments=A lightweight, private and secure web browser.
DefaultDirName={autopf}\Habrow
DefaultGroupName=Habrow
DisableProgramGroupPage=yes
; The browser is a 64-bit program.
ArchitecturesInstallIn64BitMode=x64compatible
; Windows 10 and 11.
MinVersion=10.0
; The installer never asks for administrator rights.
PrivilegesRequired=lowest
OutputDir=..\target\installer
OutputBaseFilename=habrow-{#AppVersion}-setup
; The entry in "Apps & features" and the uninstaller are created by Inno Setup itself.
UninstallDisplayIcon={app}\{#AppExeName}
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
; CODE SIGNING: not configured. See the top of this file. To enable, remove the semicolon:
;SignTool=signtool

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
; The browser needs nothing besides this file. The Microsoft Edge WebView2 Runtime is not bundled;
; Habrow tells the user where to download it when it is missing.
Source: "..\target\release\habrow.exe"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\{#AppName}"; Filename: "{app}\{#AppExeName}"
Name: "{group}\{cm:UninstallProgram,{#AppName}}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExeName}"; Tasks: desktopicon

[Run]
Filename: "{app}\{#AppExeName}"; Description: "{cm:LaunchProgram,{#AppName}}"; Flags: nowait postinstall skipifsilent
