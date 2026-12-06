# Safely cleans up the root larp\ folder by moving dev/helper scripts and source into tools\.
# Never deletes saves (data\, data-coop\), shader cache (cache\), mods\, bin\, logs\, options.ini, or game-dir.txt.
param(
    [string]$Root = (Split-Path -Parent $PSScriptRoot)
)
$ErrorActionPreference = 'Stop'

$tools  = Join-Path $Root 'tools'
$legacy = Join-Path $tools 'legacy-cmd'
New-Item -ItemType Directory -Force $tools, $legacy | Out-Null

function Move-IfPresent([string]$name, [string]$destDir) {
    $src = Join-Path $Root $name
    if (Test-Path -LiteralPath $src) {
        $dst = Join-Path $destDir $name
        if (Test-Path -LiteralPath $dst) {
            Remove-Item -LiteralPath $dst -Recurse -Force
        }
        Move-Item -LiteralPath $src -Destination $dst -Force
        Write-Host "  Moved $name -> $destDir" -ForegroundColor Gray
    }
}

Write-Host "Cleaning up $Root ..." -ForegroundColor Cyan

# Move dev & utility tools into tools\
foreach ($item in @(
    'coop-src',
    'coop-friend-kit',
    'coop-bot.exe',
    'build-coop-mod.cmd',
    'build-friend-zip.cmd',
    'run-coop-bot.cmd',
    'test-coop-upnp.cmd',
    'watch-coop-log.cmd',
    'allow-coop-firewall.cmd',
    'clone-save-to-coop.cmd'
)) {
    Move-IfPresent $item $tools
}

# Move legacy/individual .cmd launchers into tools\legacy-cmd\ (Play-GTA6.cmd replaces them cleanly)
foreach ($item in @(
    'series-x.cmd',
    'series-s.cmd',
    'series-x-coop.cmd',
    'series-s-coop.cmd',
    'launcher.cmd',
    'configure.cmd'
)) {
    Move-IfPresent $item $legacy
}

# Also remove any old temporary crash zip clutter if present? No - keep user's files safe!
Write-Host ""
Write-Host "Folder cleaned! Root now contains only:" -ForegroundColor Green
Write-Host "  Play-GTA6.cmd  (Unified Singleplayer + Online Co-op Launcher & Auto-Updater)"
Write-Host "  options.ini, game-dir.txt, mod-source.ini"
Write-Host "  bin\, mods\, data\, data-coop\, cache\, logs\, dist\, tools\"
