@echo off
setlocal
powershell -NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File "%~dp0bin\gta6-launcher.ps1" -Root "%~dp0"
if errorlevel 1 (
    powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0bin\gta6-launcher.ps1" -Root "%~dp0"
    pause
)
