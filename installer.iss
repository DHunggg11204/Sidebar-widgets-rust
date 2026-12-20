; Bộ cài Sidebar Widgets - biên dịch bằng Inno Setup 6 (build.bat gọi sẵn)
#define AppName "Sidebar Widgets"
#define AppVer  "1.1.0"
#define AppExe  "SidebarWidgets.exe"

[Setup]
AppId={{6B1D2F0E-3C5A-4B7E-9A44-2F6A8D1C7E10}
AppName={#AppName}
AppVersion={#AppVer}
AppPublisher=Hung
DefaultDirName={autopf}\SidebarWidgets
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
; Cài cho riêng người dùng hiện tại, KHÔNG cần quyền quản trị (hộp thoại cho chọn cài cho mọi người nếu muốn)
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
OutputDir=dist
OutputBaseFilename=SidebarWidgets-Setup-{#AppVer}
; Không nén: tệp chạy chỉ ~0,3 MB, nén mạnh làm entropy cao nên máy quét AI hay báo nhầm "obfuscated"
Compression=none
SolidCompression=no
WizardStyle=modern
SetupIconFile=app.ico
DisableWelcomePage=yes
DisableDirPage=yes
DisableReadyPage=yes
UninstallDisplayIcon={app}\{#AppExe}
UninstallDisplayName={#AppName}
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
CloseApplications=yes
RestartApplications=no
MinVersion=10.0

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
#ifdef HAVE_VI
Name: "vi"; MessagesFile: "compiler:Languages\Vietnamese.isl"
#endif

[CustomMessages]
en.TaskStartup=Start with Windows
en.TaskDesktop=Create a desktop icon
en.RunNow=Open Sidebar Widgets now
en.DeleteData=Also delete the settings, wallpaper and data saved by Sidebar Widgets?
#ifdef HAVE_VI
vi.TaskStartup=Khởi động cùng Windows
vi.TaskDesktop=Tạo biểu tượng ngoài màn hình
vi.RunNow=Mở Sidebar Widgets ngay
vi.DeleteData=Xoá luôn cài đặt, hình nền và dữ liệu đã lưu của Sidebar Widgets?
#endif

[Tasks]
; Mặc định KHÔNG chọn: chỉ khởi động cùng Windows khi người dùng tích chọn
Name: "startup"; Description: "{cm:TaskStartup}"; Flags: unchecked
Name: "desktopicon"; Description: "{cm:TaskDesktop}"; Flags: unchecked

[Files]
Source: "dist\{#AppExe}"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#AppExe}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; Tasks: desktopicon

[Registry]
; Ghi vào khoá Run của riêng người dùng (HKCU), không cần quản trị, không dịch vụ, không tác vụ ẩn
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "SidebarWidgets"; \
  ValueData: """{app}\{#AppExe}"" /background"; Flags: uninsdeletevalue; Tasks: startup

[Run]
Filename: "{app}\{#AppExe}"; Description: "{cm:RunNow}"; Flags: nowait postinstall skipifsilent

[Code]
procedure KillRunning;
var rc: Integer;
begin
  // Nhờ chính app tự thoát (không dùng taskkill /F)
  if FileExists(ExpandConstant('{app}\{#AppExe}')) then begin
    Exec(ExpandConstant('{app}\{#AppExe}'), '/quit', '', SW_HIDE, ewWaitUntilTerminated, rc);
    Sleep(800);
  end;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  KillRunning;
  Result := '';
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usUninstall then begin
    KillRunning;
    RegDeleteValue(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Run', 'SidebarWidgets');
  end;
  if CurUninstallStep = usPostUninstall then begin
    if MsgBox(CustomMessage('DeleteData'), mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES then
      DelTree(ExpandConstant('{localappdata}\LeftSidebarWidgets'), True, True, True);
  end;
end;
