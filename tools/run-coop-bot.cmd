@echo off
setlocal
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0bin\run-coop-bot.ps1" %*
echo.
pause
