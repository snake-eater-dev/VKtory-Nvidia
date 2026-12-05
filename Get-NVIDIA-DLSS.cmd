@echo off
rem Downloads NVIDIA Streamline / DLSS DLLs into %LOCALAPPDATA%\victory\streamline (or -To <dir>).
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0tools\get-dlss.ps1" %*
echo.
pause
