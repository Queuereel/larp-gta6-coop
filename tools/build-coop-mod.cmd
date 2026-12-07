@echo off
setlocal
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0bin\build-coop-mod.ps1"
echo.
pause
