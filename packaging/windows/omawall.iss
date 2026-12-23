; Omawall Windows Installer (Inno Setup)
; Self-contained per-user installer — no administrator privileges required.
; Build from repo root: iscc /DVersion=0.2.0-alpha.0 /DStageDir=dist/win-stage /DOutDir=dist packaging/windows/omawall.iss

#ifndef Version
  #define Version "0.2.0-alpha.0"
#endif
#ifndef StageDir
  #define StageDir "..\..\dist\win-stage"
#endif
#ifndef OutDir
  #define OutDir "..\..\dist"
#endif

[Setup]
AppId={{7E8B5F4A-3B1E-4A9E-9A21-OMAWALL00001}
AppName=Omawall
AppVersion={#Version}
AppPublisher=Omawall
AppPublisherURL=https://github.com/yash1648/omawall
DefaultDirName={localappdata}\Omawall\bin
DefaultGroupName=Omawall
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
OutputDir={#OutDir}
OutputBaseFilename=omawall-windows-x86_64-setup
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
ChangesEnvironment=yes
UninstallDisplayIcon={app}\omawall.exe

[Files]
Source: "{#StageDir}\omawall.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\*.dll"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist
Source: "{#StageDir}\LICENSE"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist
Source: "{#StageDir}\THIRD_PARTY_LICENSES.md"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist

[Icons]
Name: "{userprograms}\Omawall"; Filename: "{app}\omawall.exe"; Parameters: "gui"; WorkingDir: "{app}"; Comment: "Omawall live wallpaper engine"

[Tasks]
Name: "addtopath"; Description: "Add Omawall to your user PATH"; GroupDescription: "Additional options:"

[Registry]
Root: HKCU; Subkey: "Environment"; ValueType: expandsz; ValueName: "Path"; ValueData: "{olddata};{app}"; Tasks: addtopath; Check: NeedsAddPath(ExpandConstant('{app}'))

[Run]
Filename: "{app}\omawall.exe"; Parameters: "gui"; Description: "Launch Omawall"; Flags: nowait postinstall skipifsilent

[UninstallRun]
Filename: "{app}\omawall.exe"; Parameters: "autostart disable"; Flags: runhidden skipifdoesntexist
Filename: "{app}\omawall.exe"; Parameters: "stop"; Flags: runhidden skipifdoesntexist

[Code]
function NeedsAddPath(Param: string): boolean;
var
  OrigPath: string;
begin
  if not RegQueryStringValue(HKEY_CURRENT_USER, 'Environment', 'Path', OrigPath) then
  begin
    Result := True;
    exit;
  end;
  Result := Pos(';' + Uppercase(Param) + ';', ';' + Uppercase(OrigPath) + ';') = 0;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  PathVal: string;
  AppDir: string;
  P: Integer;
begin
  if CurUninstallStep = usPostUninstall then
  begin
    AppDir := ExpandConstant('{app}');
    if RegQueryStringValue(HKEY_CURRENT_USER, 'Environment', 'Path', PathVal) then
    begin
      P := Pos(';' + Uppercase(AppDir), Uppercase(PathVal));
      if P > 0 then
      begin
        Delete(PathVal, P, Length(AppDir) + 1);
        RegWriteExpandStringValue(HKEY_CURRENT_USER, 'Environment', 'Path', PathVal);
      end
      else if Uppercase(Copy(PathVal, 1, Length(AppDir))) = Uppercase(AppDir) then
      begin
        Delete(PathVal, 1, Length(AppDir));
        if (Length(PathVal) > 0) and (PathVal[1] = ';') then
          Delete(PathVal, 1, 1);
        RegWriteExpandStringValue(HKEY_CURRENT_USER, 'Environment', 'Path', PathVal);
      end;
    end;
  end;
end;
