@echo off
rem Downloads Microsoft Direct3D 12 Agility SDK (D3D12Core.dll) into %LOCALAPPDATA%\victory\bin\D3D12 (Windows 10 SM 6.6).
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0tools\get-d3d12.ps1" %*
echo.
pause
