; SPDX-License-Identifier: GPL-3.0-or-later
; Inno Setup script of the Windows installer. build.ps1 runs it with /DAppVersion and /DFileVersion and expects the
; PyInstaller folder in build\windows\openmupp. The installer is not signed.

#ifndef AppVersion
  #error "Run iscc with /DAppVersion=<version>"
#endif
#ifndef FileVersion
  #define FileVersion AppVersion
#endif

[Setup]
; Never change the AppId: it connects an update with the installed version
AppId={{6E0B5B0A-3C0E-4D55-9F1C-5B0E0A0D4F21}
AppName=OpenMUPP
AppVersion={#AppVersion}
AppPublisher=OpenMUPP
AppPublisherURL=https://github.com/OpenMUPP/OpenMUPP
DefaultDirName={autopf}\OpenMUPP
DefaultGroupName=OpenMUPP
DisableProgramGroupPage=yes
LicenseFile=..\..\LICENSE
OutputBaseFilename=openmupp-setup-{#FileVersion}
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
Compression=lzma2
SolidCompression=yes
; Per-machine by default. The user can choose an installation for the own account in the first dialog.
PrivilegesRequired=admin
PrivilegesRequiredOverridesAllowed=dialog
ChangesEnvironment=yes
UninstallDisplayName=OpenMUPP
WizardStyle=modern

[Tasks]
Name: addtopath; Description: "Add the folder of ""mupp"" to the PATH"; Flags: unchecked

[Files]
Source: "..\..\build\windows\openmupp\*"; DestDir: "{app}"; Flags: recursesubdirs createallsubdirs ignoreversion

[Icons]
Name: "{group}\OpenMUPP GUI"; Filename: "{app}\mupp-gui.exe"
; The prompt has "mupp" on its PATH, also without the task addtopath
Name: "{group}\OpenMUPP command prompt"; Filename: "{cmd}"; Parameters: "/K set ""PATH={app};%PATH%"" && mupp --help"; WorkingDir: "{userdocs}"
Name: "{group}\Uninstall OpenMUPP"; Filename: "{uninstallexe}"

[Code]
function EnvKey: String;
begin
  if IsAdminInstallMode then
    Result := 'SYSTEM\CurrentControlSet\Control\Session Manager\Environment'
  else
    Result := 'Environment';
end;

function EnvRoot: Integer;
begin
  if IsAdminInstallMode then Result := HKEY_LOCAL_MACHINE else Result := HKEY_CURRENT_USER;
end;

function NeedsAddPath: Boolean;
var
  Paths: String;
begin
  if not RegQueryStringValue(EnvRoot, EnvKey, 'Path', Paths) then Paths := '';
  Result := Pos(';' + Uppercase(ExpandConstant('{app}')) + ';', ';' + Uppercase(Paths) + ';') = 0;
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  Paths: String;
begin
  if (CurStep = ssPostInstall) and WizardIsTaskSelected('addtopath') and NeedsAddPath then
  begin
    if not RegQueryStringValue(EnvRoot, EnvKey, 'Path', Paths) then Paths := '';
    if (Paths <> '') and (Paths[Length(Paths)] <> ';') then Paths := Paths + ';';
    // REG_EXPAND_SZ keeps the other entries that use %VARIABLES%
    if not RegWriteExpandStringValue(EnvRoot, EnvKey, 'Path', Paths + ExpandConstant('{app}')) then
      MsgBox('The installer could not add the folder to the PATH.', mbError, MB_OK);
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Paths: String;
  P: Integer;
begin
  if CurUninstallStep = usPostUninstall then
  begin
    if RegQueryStringValue(EnvRoot, EnvKey, 'Path', Paths) then
    begin
      Paths := ';' + Paths + ';';
      P := Pos(';' + Uppercase(ExpandConstant('{app}')) + ';', Uppercase(Paths));
      if P > 0 then
      begin
        Delete(Paths, P, Length(ExpandConstant('{app}')) + 1);
        Paths := Copy(Paths, 2, Length(Paths) - 2);
        RegWriteExpandStringValue(EnvRoot, EnvKey, 'Path', Paths);
      end;
    end;
  end;
end;
