@echo off
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0bin\clone-save.ps1" %*
pause
