#define MyAppName "FreeSpeak"
#define MyAppExeName "FreeSpeak.exe"
; CI can package a test baseline from a different payload directory.
#ifndef PayloadDir
  #define PayloadDir "..\dist\FreeSpeak"
#endif
#define PayloadExe AddBackslash(AddBackslash(SourcePath) + PayloadDir) + MyAppExeName
#ifndef MyAppVersion
  #define MyAppVersion GetStringFileInfo(PayloadExe, "ProductVersion")
#endif
#ifndef MyAppVersionInfo
  #define MyAppVersionInfo GetVersionNumbersString(PayloadExe)
#endif
#define MyAppPublisher "Ahmi Darrow"
#define MyAppURL "https://github.com/AhmiDarrow/FreeSpeak"

[Setup]
; New AppId; do not reuse the Hearth GUID.
AppId={{F0024AC7-93CE-4CC8-8895-51A94AF3465F}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppName} {#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppPublisherURL={#MyAppURL}
AppSupportURL={#MyAppURL}
AppUpdatesURL={#MyAppURL}
DefaultDirName={autopf}\FreeSpeak
DefaultGroupName=FreeSpeak
DisableProgramGroupPage=yes
DisableDirPage=yes
DisableReadyPage=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog commandline
; Per-user by default so installs and in-app updates never raise UAC.
; An existing all-users install keeps its mode on update (UsePreviousPrivileges).
OutputDir=..\dist
OutputBaseFilename=FreeSpeakSetup
SetupIconFile=..\branding\icon\freespeak.ico
UninstallDisplayIcon={app}\{#MyAppExeName}
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
ArchitecturesInstallIn64BitMode=x64compatible
CloseApplications=yes
MinVersion=10.0
VersionInfoVersion={#MyAppVersionInfo}
VersionInfoCompany={#MyAppPublisher}
VersionInfoDescription=FreeSpeak installer
VersionInfoProductName={#MyAppName}
LicenseFile=..\LICENSE
ShowLanguageDialog=no
LanguageDetectionMethod=uilanguage
#ifdef SIGNBUILD
SignTool=freespeaksign $f
SignedUninstaller=yes
#endif

[Languages]
; The installer speaks the languages FreeSpeak itself ships, chosen from the
; system's language without asking (ShowLanguageDialog=no below).
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "spanish"; MessagesFile: "compiler:Languages\Spanish.isl"

[CustomMessages]
; English is the default for every language; a language overrides it below.
DesktopIcon=Create a desktop shortcut
TrustCert=Trust the FreeSpeak publisher certificate (optional; helps Windows recognize later updates)
AdditionalOptions=Additional options:
OpenNow=Open FreeSpeak now
ShortcutComment=Accountless encrypted chat and voice
spanish.DesktopIcon=Crear un acceso directo en el escritorio
spanish.TrustCert=Confiar en el certificado del editor de FreeSpeak (opcional; ayuda a Windows a reconocer las próximas actualizaciones)
spanish.AdditionalOptions=Opciones adicionales:
spanish.OpenNow=Abrir FreeSpeak ahora
spanish.ShortcutComment=Chat y voz cifrados, sin cuentas

[Tasks]
Name: "desktopicon"; Description: "{cm:DesktopIcon}"; GroupDescription: "{cm:AdditionalOptions}"; Flags: checkedonce
Name: "trustcert"; Description: "{cm:TrustCert}"; GroupDescription: "{cm:AdditionalOptions}"; Flags: unchecked

[Files]
Source: "{#PayloadDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs
; The built-in themes' art (the program looks in assets\themes beside itself). No
; skipifsourcedoesntexist: a build without it fails here.
Source: "..\crates\freespeak-ui\assets\themes\*"; DestDir: "{app}\assets\themes"; Flags: ignoreversion recursesubdirs createallsubdirs
Source: "FreeSpeak.cer"; DestDir: "{app}"; Flags: ignoreversion
Source: "trust-freespeak-cert.cmd"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\FreeSpeak"; Filename: "{app}\{#MyAppExeName}"; Comment: "{cm:ShortcutComment}"
Name: "{autodesktop}\FreeSpeak"; Filename: "{app}\{#MyAppExeName}"; Comment: "{cm:ShortcutComment}"; Tasks: desktopicon

[Registry]
; Never persist via a Run key (a Defender heuristic). There is no autostart task.

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "{cm:OpenNow}"; Flags: nowait postinstall skipifsilent
; In-app updates run Setup silently with /RELAUNCH=1 and /RELAUNCHFILE
; (one original argument per line). Start FreeSpeak again once Setup has
; closed the old window. --wait-instance makes the new window wait for the
; old one to exit instead of handing off to it. The file's other arguments
; (including --data) are passed through so the relaunch keeps the same
; data directory and flags.
; Per-user install: Setup already runs as the user, so runhidden alone
; (runasoriginaluser can go through explorer and land a window on the
; interactive desktop). FREESPEAK_CI_QUIET keeps the relaunched app quiet.
Filename: "{app}\{#MyAppExeName}"; Parameters: "{code:RelaunchParams}"; Flags: nowait runhidden; Check: ShouldRelaunch and not IsAdminInstallMode
; All-users install: Setup is elevated, so relaunch with the original user's
; (non-elevated) rights; FreeSpeak must never come back as administrator.
Filename: "{app}\{#MyAppExeName}"; Parameters: "{code:RelaunchParams}"; Flags: nowait runhidden runasoriginaluser; Check: ShouldRelaunch and IsAdminInstallMode


[Code]
function ShouldRelaunch(): Boolean;
begin
  Result := WizardSilent and (ExpandConstant('{param:RELAUNCH|0}') = '1');
end;

{ One argument quoted the way Windows programs split their command line
  (CommandLineToArgvW): backslashes count only before a quote, so those
  are doubled, a quote becomes \", and backslashes at the end are doubled
  so they do not swallow the closing quote ("C:\dir\" would). }
function QuoteArg(const S: String): String;
var
  I, J, Slashes: Integer;
begin
  Result := '"';
  Slashes := 0;
  for I := 1 to Length(S) do
  begin
    if S[I] = '\' then
      Slashes := Slashes + 1
    else
    begin
      if S[I] = '"' then
      begin
        for J := 1 to Slashes + 1 do
          Result := Result + '\';
      end;
      Slashes := 0;
    end;
    Result := Result + S[I];
  end;
  for J := 1 to Slashes do
    Result := Result + '\';
  Result := Result + '"';
end;

{ `--wait-instance` plus the original argv, one argument per line in the
  UTF-8 file passed as /RELAUNCHFILE. Missing file still relaunches.
  A scripted constant requires (Param: String): String. Param is unused. }
function RelaunchParams(Param: String): String;
var
  Path, Line: String;
  Lines: TArrayOfString;
  I: Integer;
begin
  Result := '--wait-instance';
  Path := ExpandConstant('{param:RELAUNCHFILE|}');
  if (Path <> '') and FileExists(Path) and LoadStringsFromFile(Path, Lines) then
  begin
    for I := 0 to GetArrayLength(Lines) - 1 do
    begin
      Line := Trim(Lines[I]);
      if Line <> '' then
        Result := Result + ' ' + QuoteArg(Line);
    end;
  end;
end;

procedure Netsh(Params: String);
var
  ResultCode: Integer;
begin
  Exec(ExpandConstant('{sys}\netsh.exe'), Params, '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  ResultCode: Integer;
begin
  if CurStep = ssPostInstall then
  begin
    if IsAdminInstallMode then
    begin
      Netsh('advfirewall firewall delete rule name="FreeSpeak chat and voice (TCP)"');
      Netsh('advfirewall firewall delete rule name="FreeSpeak voice (UDP)"');
      Netsh('advfirewall firewall delete rule name="FreeSpeak relay (TCP)"');
      { Only FreeSpeak may take the port: without program= any program could listen on it. }
      Netsh('advfirewall firewall add rule name="FreeSpeak chat and voice (TCP)" dir=in action=allow protocol=TCP localport=7420 profile=private program="' + ExpandConstant('{app}\{#MyAppExeName}') + '"');
      Netsh('advfirewall firewall add rule name="FreeSpeak voice (UDP)" dir=in action=allow protocol=UDP localport=7420 profile=private program="' + ExpandConstant('{app}\{#MyAppExeName}') + '"');
      { The built-in relay's usual port, and only it: a rule with no port would let in every port
        FreeSpeak.exe listens on. A relay port changed in Host settings needs its own rule, or
        Windows asks the first time. }
      Netsh('advfirewall firewall add rule name="FreeSpeak relay (TCP)" dir=in action=allow protocol=TCP localport=7430 profile=private program="' + ExpandConstant('{app}\{#MyAppExeName}') + '"');
    end;
    if WizardIsTaskSelected('trustcert') then
    begin
      if IsAdminInstallMode then
        Exec(ExpandConstant('{sys}\certutil.exe'), ' -addstore TrustedPublisher "' + ExpandConstant('{app}\FreeSpeak.cer') + '"', '', SW_HIDE, ewWaitUntilTerminated, ResultCode)
      else
        Exec(ExpandConstant('{sys}\certutil.exe'), ' -user -addstore TrustedPublisher "' + ExpandConstant('{app}\FreeSpeak.cer') + '"', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
    end;
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if (CurUninstallStep = usUninstall) and IsAdminInstallMode then
  begin
    Netsh('advfirewall firewall delete rule name="FreeSpeak chat and voice (TCP)"');
    Netsh('advfirewall firewall delete rule name="FreeSpeak voice (UDP)"');
    Netsh('advfirewall firewall delete rule name="FreeSpeak relay (TCP)"');
  end;
end;
