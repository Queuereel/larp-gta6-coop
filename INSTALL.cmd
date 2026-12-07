@echo off
title GTA VI co-op update
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0update-files\install-update.ps1"
if errorlevel 1 (echo.& echo Update NOT installed - see the message above.) 
echo.
pause
