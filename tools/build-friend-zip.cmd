@echo off
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0bin\build-friend-zip.ps1" %*
pause
