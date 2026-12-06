# Clones the main playthrough save (data\7952987A\) into an isolated profile directory
# (default: data-coop\7952987A\) without touching the main playthrough save.
# Safe to re-run: backs up any existing target profile to backups\ first and refuses to run while larp.exe is active.
param(
    [string]$Slot = 'coop',
    [string]$TitleId = '7952987A',
    [switch]$Force
)
$ErrorActionPreference = 'Stop'

if ($Slot -notmatch '^[a-zA-Z0-9_-]+$' -or $Slot -eq 'main') {
    throw "Invalid slot name '$Slot'. Use letters, numbers, '-' or '_' (not 'main')."
}

$running = Get-Process -Name 'larp' -ErrorAction SilentlyContinue
if ($running) {
    throw "larp.exe is currently running (PID: $($running.Id -join ', ')). Close the game before cloning saves so XGameSave containers are not copied mid-write."
}

$bin  = $PSScriptRoot
$here = Split-Path -Parent $bin

$srcData  = Join-Path $here 'data'
$srcTitle = Join-Path $srcData $TitleId
$srcSaves = Join-Path $srcTitle 'saves'
if (-not (Test-Path $srcSaves)) {
    $appData = Join-Path (Join-Path $env:LOCALAPPDATA 'larp') 'data'
    $altTitle = Join-Path $appData $TitleId
    if (Test-Path (Join-Path $altTitle 'saves')) {
        $srcTitle = $altTitle
        $srcSaves = Join-Path $altTitle 'saves'
    } else {
        throw "Main save folder not found at $srcSaves (or $altTitle\saves). Launch Singleplayer once first."
    }
}

$dstData  = Join-Path $here ("data-$Slot")
$dstTitle = Join-Path $dstData $TitleId

# Back up any existing target profile before overwriting
if (Test-Path $dstTitle) {
    if (-not $Force) {
        $stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
        $backupRoot = Join-Path $here 'backups'
        $backupDir  = Join-Path $backupRoot ("data-$Slot-$stamp")
        New-Item -ItemType Directory -Force $backupDir | Out-Null
        Write-Host "Backing up existing data-$Slot to $backupDir ..."
        Copy-Item -LiteralPath $dstTitle -Destination $backupDir -Recurse -Force
    }
    Remove-Item -LiteralPath $dstTitle -Recurse -Force
}

New-Item -ItemType Directory -Force $dstTitle | Out-Null

# Copy saves\, storage\ (if present), and settings.ini (skip temp\ and crashes.log so the clone starts clean)
Write-Host "Cloning saves from $srcTitle -> $dstTitle ..."
Copy-Item -LiteralPath $srcSaves -Destination (Join-Path $dstTitle 'saves') -Recurse -Force

$srcStorage = Join-Path $srcTitle 'storage'
if (Test-Path $srcStorage) {
    Write-Host "Cloning storage container ..."
    Copy-Item -LiteralPath $srcStorage -Destination (Join-Path $dstTitle 'storage') -Recurse -Force
}

$srcSettings = Join-Path $srcTitle 'settings.ini'
if (Test-Path $srcSettings) {
    Copy-Item -LiteralPath $srcSettings -Destination (Join-Path $dstTitle 'settings.ini') -Force
}

Write-Host ""
Write-Host "Done! Isolated profile 'data-$Slot' is ready at:"
Write-Host "  $dstTitle"
Write-Host "Your main playthrough in $srcTitle was not modified."
