; Lemon installer (Inno Setup 6). Per-user install, no admin prompt.
;
; Built by .github/workflows/release.yml (build job) into dist\:
;   ISCC.exe /DAppVersion=<Cargo.toml version> /DSourceExe=<path to local-ai-chat.exe> /O<out dir> packaging\installer\lemon.iss
; Output: Lemon-Setup-<version>-x64.exe
;
; Installs to %LOCALAPPDATA%\Programs\Lemon. That folder is writable by the user,
; so the built-in auto-updater (src/update.rs swaps local-ai-chat.exe in place)
; keeps working without admin rights. The exe keeps its old name for compatibility.
; Uninstall removes the program folder only: chats and settings
; (%APPDATA%\LocalAiChat) and models (%LOCALAPPDATA%\LocalAiChat) stay.
;
; This file must stay UTF-8 with BOM (Arabic strings).

#ifndef AppVersion
  #error Pass the version: ISCC /DAppVersion=x.y.z
#endif
#ifndef SourceExe
  #define SourceExe "..\..\target\release\local-ai-chat.exe"
#endif
; Named mutex of src/single_instance.rs: setup and uninstall ask to close a running Lemon.
#ifndef AppMutexName
  #define AppMutexName "Local\LocalAiChat.SingleInstance"
#endif

#define AppExe "local-ai-chat.exe"

[Setup]
; Never change AppId: it ties upgrades and the uninstaller to earlier installs.
AppId={{5A88172E-0F61-42E5-8A86-E6EE627D4CB1}
AppName=Lemon
AppVersion={#AppVersion}
AppVerName=Lemon {#AppVersion}
AppPublisher=FastKiwi
AppPublisherURL=https://fastkiwi.app/
AppSupportURL=https://github.com/sarmadiq9090-coder/local-ai-chat/issues
AppUpdatesURL=https://github.com/sarmadiq9090-coder/local-ai-chat/releases
AppMutex={#AppMutexName}
PrivilegesRequired=lowest
DefaultDirName={localappdata}\Programs\Lemon
DisableDirPage=yes
DefaultGroupName=Lemon
DisableProgramGroupPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
OutputBaseFilename=Lemon-Setup-{#AppVersion}-x64
SetupIconFile=..\..\assets\icon.ico
UninstallDisplayIcon={app}\{#AppExe}
UninstallDisplayName=Lemon
VersionInfoProductName=Lemon
VersionInfoProductTextVersion={#AppVersion}
VersionInfoCompany=FastKiwi
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
ShowLanguageDialog=auto

[Languages]
; Arabic first: it is the default when Windows' language is neither.
Name: "ar"; MessagesFile: "compiler:Languages\Arabic.isl"
Name: "en"; MessagesFile: "compiler:Default.isl"

[CustomMessages]
ar.DataKept=أُزيل ليمون. محادثاتك وإعداداتك والموديلات التي نزّلتها بقيت في مكانها:%n%n%1%n%2%n%nاحذف هذين المجلدين بنفسك إن أردت إزالتها أيضًا.
en.DataKept=Lemon was removed. Your chats, settings and downloaded models were kept:%n%n%1%n%2%n%nDelete these folders yourself if you want them gone too.

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#SourceExe}"; DestDir: "{app}"; DestName: "{#AppExe}"; Flags: ignoreversion
Source: "..\..\THIRD-PARTY-NOTICES.txt"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Lemon"; Filename: "{app}\{#AppExe}"
Name: "{autodesktop}\Lemon"; Filename: "{app}\{#AppExe}"; Tasks: desktopicon

[Run]
Filename: "{app}\{#AppExe}"; Description: "{cm:LaunchProgram,Lemon}"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
; Files the app itself writes next to the exe (auto-update swap, engine).
Type: files; Name: "{app}\local-ai-chat.old.exe"
Type: files; Name: "{app}\local-ai-chat.new.exe"
Type: filesandordirs; Name: "{app}\engine"
Type: dirifempty; Name: "{app}"

[Code]
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usPostUninstall then
    SuppressibleMsgBox(FmtMessage(CustomMessage('DataKept'), [
      ExpandConstant('{userappdata}\LocalAiChat'), ExpandConstant('{localappdata}\LocalAiChat')]),
      mbInformation, MB_OK, IDOK);
end;
