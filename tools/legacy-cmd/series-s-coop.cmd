@echo off
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0bin\launch-coop.ps1" -SeriesS %*
pause
