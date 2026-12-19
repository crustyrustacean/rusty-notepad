;; This Source Code Form is subject to the terms of the Mozilla Public
;; License, v. 2.0. If a copy of the MPL was not distributed with this
;; file, You can obtain one at http://mozilla.org/MPL/2.0/.
;; installer/setup.iss - the Windows installer, compiled by Inno Setup 7.
;;
;;   iscc installer\setup.iss
;;
;; produces target\release\rusty-notepad-<version>-setup.exe: one file
;; that installs, appears in Add/Remove Programs, puts a shortcut in
;; Start, offers "Open with" for .txt, and uninstalls cleanly.
;;
;; The version is read FROM THE EXE by the preprocessor below (its
;; VERSIONINFO, which build.rs generates from Cargo.toml) - so the
;; installer cannot drift from the binary it carries. Build --release
;; before compiling this.
;;
;; Per-user, by design: PrivilegesRequired=lowest installs into
;; %LocalAppData%\Programs with no UAC prompt - what VS Code's user
;; installer does. A notepad does not need the machine.

#define MyAppName "Rusty NotePad"
#define MyAppPublisher "crustyrustacean"
#define MyAppExeName "rusty-notepad.exe"
#define MyAppURL "https://github.com/crustyrustacean/rusty-notepad"

;; --- the version, from the binary itself -----------------------------
;; The exe carries a VERSIONINFO resource (build.rs generates it from
;; Cargo.toml), and ISPP reads it back with GetFileVersion. The installer
;; takes its version from the thing it installs: it cannot be wrong about
;; what is inside it, and there is no second parse of Cargo.toml.
#define MyAppExePath "..\target\release\" + MyAppExeName
#define MyAppVersion GetFileVersion(MyAppExePath)
#if MyAppVersion == ""
  #error Could not read the version from the exe - build --release first
#endif

[Setup]
AppId={{rusty-notepad-0E7B2A1C-4D3E-4F5A-9B8C-rusty-notepad}}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppName} {#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppPublisherURL={#MyAppURL}
AppSupportURL={#MyAppURL}
VersionInfoVersion={#MyAppVersion}
; The installer's OWN version resource, from the same script.
VersionInfoProductName={#MyAppName} Setup
VersionInfoCompany={#MyAppPublisher}
; The same line build.rs writes into the app's resource, so setup.exe's
; Properties > Details and rusty-notepad.exe's say the same thing.
VersionInfoCopyright=Copyright (c) 2026 Jeff Mitchell. Mozilla Public License 2.0
DefaultDirName={localappdata}\Programs\{#MyAppName}
DefaultGroupName={#MyAppName}
DisableProgramGroupPage=yes
; Per-user: no UAC, no Program Files, no admin to uninstall.
PrivilegesRequired=lowest
; The uninstall entry's icon and name in Add/Remove Programs.
UninstallDisplayIcon={app}\{#MyAppExeName}
UninstallDisplayName={#MyAppName}
; No "may run on" preamble for a hobby app: Windows 10+.
MinVersion=10.0
; The exe is x64; Inno 7 defaults to a 64-bit installer for it.
OutputDir=..\target\release
OutputBaseFilename=rusty-notepad-{#MyAppVersion}-setup
; The setup exe's own icon is the app's, so it looks like itself.
SetupIconFile=..\assets\icon.ico
Compression=lzma2
SolidCompression=yes
; The exe carries its own VERSIONINFO (build.rs); Inno reads it for the
; "already installed" version compare.
WizardStyle=stellar
; Tight, quiet, no fluff: a notepad installer should be one screen.
DisableWelcomePage=yes
DisableReadyPage=yes
; "Close the app first" is the app's own job; it is single-instance, so
; CloseApplications lets Inno ask, politely.
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
;; The one optional thing: the .txt association. On by default - it is
;; what makes it feel like a real app - and the ONE registry write,
;; so uninstall is provably clean.
Name: "assoctxt"; Description: "&Open .txt files with {#MyAppName}"; GroupDescription: "File association:"
Name: "desktopicon"; Description: "&Create a desktop shortcut"; GroupDescription: "Additional shortcuts:"

[Files]
Source: "..\target\release\{#MyAppExeName}"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"
Name: "{group}\Uninstall {#MyAppName}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; Tasks: desktopicon

[Registry]
;; "Open with" for .txt: a ProgID the app owns, offered to the user's
;; "Open with" menu. This does NOT take over the default - Windows
;; guards that, per user, in Settings - it only makes the app a choice.
;; The flag is on the PROGID ROOT, not on \command: uninsdeletekey
;; removes the key it is on, and an empty shell\open tree was left
;; behind when it sat on the leaf (found by the uninstall hand check).
Root: HKCU; Subkey: "Software\Classes\{#MyAppExeName}"; ValueType: string; ValueData: "Rusty NotePad text file"; Flags: uninsdeletekey; Tasks: assoctxt
Root: HKCU; Subkey: "Software\Classes\{#MyAppExeName}\shell\open\command"; ValueType: string; ValueData: """{app}\{#MyAppExeName}"" ""%1"""; Tasks: assoctxt
Root: HKCU; Subkey: "Software\Classes\.txt\OpenWithProgids"; ValueType: string; ValueName: "{#MyAppExeName}"; ValueData: ""; Flags: uninsdeletevalue; Tasks: assoctxt

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "&Launch {#MyAppName}"; Flags: nowait postinstall skipifsilent

;; [PAIN] #57 - uninsdeletekey deletes the KEY it is on, and nothing above.
;; With the flag on \shell\open\command, uninstall left an empty
;; shell\open tree under the ProgID. The flag belongs on the root, and
;; the hand check - install, uninstall, enumerate the registry - is
;; what finds it; no compile does.
;;
;; [PAIN] #58 - a heredoc is not a place for a path. "\target" arrived as
;; TAB + "arget"; "\release" as CR + "elease"; and repr() shows a CR
;; INSIDE a line and the CR ENDING a line identically. The only honest
;; view of a text file with backslashes is bytes split on "\n". Write
;; such files from a raw string, or line-addressed as bytes.
