@echo off
chcp 65001 >nul
title Tao bo cai Sidebar Widgets
call "%~dp0build.bat"
echo.
if exist "%~dp0dist\SidebarWidgets-Setup-1.1.0.exe" (
  echo Mo thu muc chua bo cai...
  start "" explorer "%~dp0dist"
) else (
  echo Chua tao duoc bo cai. Doc thong bao o tren, hoac gui lai cho nguoi ho tro.
)
pause
