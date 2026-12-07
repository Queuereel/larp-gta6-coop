# Installs the co-op update into the launcher folder this package was extracted into.
# Makes a backup first (the launcher's "Roll Back Last Update" button or RESTORE.cmd undoes it).
param([string]$Root = (Split-Path -Parent $PSScriptRoot))
$ErrorActionPreference = 'Stop'
$src = $PSScriptRoot
$Root = $Root.TrimEnd('\')

$launcherExes = @(Get-ChildItem -LiteralPath $Root -File -Filter 'GTA6-Coop-Launcher*.exe')
if (-not $launcherExes -and -not (Test-Path -LiteralPath (Join-Path $Root 'mods'))) {
    throw "This does not look like your GTA VI co-op launcher folder:`n  $Root`nExtract the zip into the folder that has GTA6-Coop-Launcher.exe and the mods\ folder, then run INSTALL.cmd again."
}
if (Get-Process -Name 'larp' -ErrorAction SilentlyContinue) {
    throw 'Close GTA VI first, then run INSTALL.cmd again.'
}
foreach ($p in Get-CimInstance Win32_Process -Filter "Name='powershell.exe'") {
    if ($p.CommandLine -like '*gta6-launcher.ps1*') { throw 'Close the co-op launcher window first, then run INSTALL.cmd again.' }
}

# 1. Backup in the launcher's format
$tracked = @('mods\coop_mod.dll', 'mods\coop.ini', 'tools\coop-bot.exe', 'bin\gta6-launcher.ps1', 'bin\launch-coop.ps1',
    'bin\clone-save.ps1', 'bin\cleanup-larp-folder.ps1', 'bin\build-release-packs.ps1', 'bin\.launcher-embedded-stamp',
    'Play-GTA6.cmd', 'launcher-updates.ini')
$dir = Join-Path $Root ('backups\before-coop-update-' + (Get-Date -Format 'yyyyMMdd-HHmmss-fff'))
New-Item -ItemType Directory -Force $dir | Out-Null
$files = @($tracked | Where-Object { Test-Path -LiteralPath (Join-Path $Root $_) })
foreach ($r in $files) {
    $d = Join-Path $dir $r
    New-Item -ItemType Directory -Force (Split-Path -Parent $d) | Out-Null
    Copy-Item -LiteralPath (Join-Path $Root $r) -Destination $d -Force
}
$cmd = @('@echo off', 'rem Puts back the co-op files saved in this folder. Close the game first.', 'cd /d "%~dp0"')
foreach ($r in $files) { $cmd += "copy /y `"$r`" `"..\..\$r`" >nul" }
$mainExe = $null
$i = 0
foreach ($e in $launcherExes) {
    $name = if ($i -eq 0) { 'launcher.exe' } else { "launcher-$i.exe" }
    Copy-Item -LiteralPath $e.FullName -Destination (Join-Path $dir $name) -Force
    $cmd += "copy /y `"$name`" `"$($e.FullName)`" >nul"
    if ($i -eq 0) { $mainExe = $e.FullName }
    $i++
}
$cmd += @('echo Restored. Start the launcher again.', 'pause')
Set-Content -LiteralPath (Join-Path $dir 'RESTORE.cmd') -Value $cmd -Encoding ASCII
Set-Content -LiteralPath (Join-Path $dir 'files.txt') -Value $files -Encoding ASCII
Set-Content -LiteralPath (Join-Path $dir 'backup.ini') -Encoding ASCII -Value @(
    'reason = coop-update', "created = $(Get-Date -Format s)", 'edition = previous co-op version', "launcher_exe = $mainExe")
Write-Host "Backup saved: $dir"

# 2. Install
New-Item -ItemType Directory -Force (Join-Path $Root 'mods'), (Join-Path $Root 'tools') | Out-Null
Copy-Item -LiteralPath (Join-Path $src 'mods\coop_mod.dll') -Destination (Join-Path $Root 'mods\coop_mod.dll') -Force
Copy-Item -LiteralPath (Join-Path $src 'tools\coop-bot.exe') -Destination (Join-Path $Root 'tools\coop-bot.exe') -Force
$newExe = Join-Path $src 'GTA6-Coop-Launcher.exe'
# Replace every old launcher exe: an old one would put its old scripts back when opened.
if ($launcherExes) {
    foreach ($e in $launcherExes) { Copy-Item -LiteralPath $newExe -Destination $e.FullName -Force }
    $useExe = $launcherExes[0].FullName
} else {
    $useExe = Join-Path $Root 'GTA6-Coop-Launcher.exe'
    Copy-Item -LiteralPath $newExe -Destination $useExe -Force
}
# Unpack the new launcher scripts into bin\ without opening the window.
$p = Start-Process -FilePath $useExe -ArgumentList '--bootstrap-only' -Wait -PassThru
if ($p.ExitCode -ne 0) { throw "The new launcher could not unpack its scripts (code $($p.ExitCode))." }
Write-Host ''
Write-Host 'Update installed.' -ForegroundColor Green
Write-Host "Start the game with: $(Split-Path -Leaf $useExe)"
