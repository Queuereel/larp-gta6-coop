@echo off
rem Installs prebuilt\coop_mod.dll into your Larp mods folder. Run it after every Pull.
rem Add -Reset after the file name to pick the Larp folder again.
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%~dp0prebuilt\install.ps1" %*
pause
