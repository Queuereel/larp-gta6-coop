@echo off
setlocal
powershell -NoProfile -ExecutionPolicy Bypass -Command "$p = Join-Path (Join-Path '%~dp0'.TrimEnd('\') 'logs') 'coop-mod.log'; Write-Host ('Watching ' + $p + ' (Ctrl+C to close)...') -ForegroundColor Cyan; while (-not (Test-Path $p)) { Start-Sleep -Milliseconds 500 }; Get-Content -LiteralPath $p -Tail 40 -Wait"
