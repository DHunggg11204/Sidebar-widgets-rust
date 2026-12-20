@echo off
chcp 65001 >nul
setlocal EnableDelayedExpansion
cd /d "%~dp0"
set "VER=1.1.0"

rem ===== Bản Rust: cần Rust (https://rustup.rs) và Visual Studio Build Tools (C++) =====
where cargo >nul 2>&1 || ( echo [LOI] Chua cai Rust. Cai tu https://rustup.rs roi chay lai. & exit /b 1 )
if not exist dist mkdir dist

cargo build --release --locked
if errorlevel 1 ( echo [LOI] Bien dich that bai. Gui toan bo thong bao loi ben tren de sua. & exit /b 1 )
copy /y target\release\SidebarWidgets.exe dist\SidebarWidgets.exe >nul

rem ===== Ký số (tuỳ chọn): đặt SIGN_CMD, ví dụ  signtool sign /fd SHA256 /a /tr http://timestamp.digicert.com /td SHA256 =====
if defined SIGN_CMD ( call %SIGN_CMD% "dist\SidebarWidgets.exe" || exit /b 1 ) else echo [LUU Y] Chua ky so: Windows SmartScreen se canh bao nguoi dung.

rem ===== Bộ cài Inno Setup =====
set "ISCC="
for %%I in ("%ProgramFiles(x86)%\Inno Setup 6\ISCC.exe" "%ProgramFiles%\Inno Setup 6\ISCC.exe" "%LocalAppData%\Programs\Inno Setup 6\ISCC.exe") do if exist "%%~I" set "ISCC=%%~I"
if defined ISCC (
  "%ISCC%" installer.iss || exit /b 1
  if defined SIGN_CMD call %SIGN_CMD% "dist\SidebarWidgets-Setup-%VER%.exe"
) else echo [CANH BAO] Chua cai Inno Setup 6: bo qua buoc tao bo cai.

rem ===== Bản Portable + mã SHA-256 =====
powershell -NoProfile -Command "if (Test-Path 'dist\SidebarWidgets-Portable-%VER%.zip') { Remove-Item 'dist\SidebarWidgets-Portable-%VER%.zip' }; Compress-Archive -Path 'dist\SidebarWidgets.exe' -DestinationPath 'dist\SidebarWidgets-Portable-%VER%.zip'"
powershell -NoProfile -Command "Get-ChildItem dist\*.exe,dist\*.zip | ForEach-Object { '{0}  {1}' -f (Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash.ToLower(), $_.Name } | Set-Content -Encoding ascii dist\SHA256SUMS.txt"
echo.
echo XONG. Ket qua trong thu muc dist\ :
dir /b dist\*.exe dist\*.zip dist\SHA256SUMS.txt
