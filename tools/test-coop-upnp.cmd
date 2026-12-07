@echo off
setlocal
if not exist "%~dp0coop-bot.exe" (
    echo coop-bot.exe not built yet! Double-click build-coop-mod.cmd first.
    echo.
    pause
    exit /b 1
)
"%~dp0coop-bot.exe" --test-upnp --port 27960
echo.
pause
