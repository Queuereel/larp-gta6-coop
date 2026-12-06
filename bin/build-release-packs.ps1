# Builds TWO clean distribution zips in dist\:
#   1. dist\larp-coop-mod-pack.zip   (~500 KB) -> Upload THIS ONE zip to Google Drive (shared "Anyone with the link").
#                                                  Contains GPU-agnostic mods\coop_mod.dll, tools\coop-bot.exe, and co-op scripts.
#   2. dist\GTA6-Coop-Launcher.zip   (~25 KB)  -> Send THIS tiny zip to any friend (NVIDIA or AMD)!
#                                                  Contains Play-GTA6.cmd, bin\gta6-launcher.ps1, mod-source.ini (with your Drive link!),
#                                                  bin\launch-coop.ps1, bin\clone-save.ps1, and INSTALL_FOR_AI.md.
#                                                  When your friend opens Play-GTA6.cmd and clicks "FIX & INSTALL EVERYTHING", it:
#                                                    - Auto-downloads the official larp build for their GPU (NVIDIA or AMD) from GitHub
#                                                    - Auto-downloads larp-coop-mod-pack.zip from your Google Drive!
param(
    [string]$Root = (Split-Path -Parent $PSScriptRoot)
)
$ErrorActionPreference = 'Stop'
$Root = $Root.TrimEnd('\', '/')

$binDir   = Join-Path $Root 'bin'
$modsDir  = Join-Path $Root 'mods'
$toolsDir = Join-Path $Root 'tools'
$distDir  = Join-Path $Root 'dist'
New-Item -ItemType Directory -Force $distDir | Out-Null

$dllPath = Join-Path $modsDir 'coop_mod.dll'
if (-not (Test-Path -LiteralPath $dllPath)) {
    throw "mods\coop_mod.dll not found! Run build-coop-mod.cmd first."
}

$botPath = Join-Path $toolsDir 'coop-bot.exe'
if (-not (Test-Path -LiteralPath $botPath)) { $botPath = Join-Path $Root 'coop-bot.exe' }

$kitDir = Join-Path $toolsDir 'coop-friend-kit'
if (-not (Test-Path -LiteralPath $kitDir)) { $kitDir = Join-Path $Root 'coop-friend-kit' }

$stageMod = Join-Path $env:TEMP ('larp-modpack-' + [guid]::NewGuid().ToString('n'))
$stageLch = Join-Path $env:TEMP ('larp-launcher-' + [guid]::NewGuid().ToString('n'))
New-Item -ItemType Directory -Force $stageMod, $stageLch | Out-Null

try {
    # === 1. Build dist\larp-coop-mod-pack.zip (for Google Drive — works on NVIDIA & AMD) ===
    $mMods  = Join-Path $stageMod 'mods'
    $mBin   = Join-Path $stageMod 'bin'
    $mTools = Join-Path $stageMod 'tools'
    New-Item -ItemType Directory -Force $mMods, $mBin, $mTools | Out-Null

    Copy-Item -LiteralPath $dllPath -Destination (Join-Path $mMods 'coop_mod.dll') -Force
    $kitIni = Join-Path (Join-Path $kitDir 'mods') 'coop.ini'
    if (Test-Path -LiteralPath $kitIni) {
        Copy-Item -LiteralPath $kitIni -Destination (Join-Path $mMods 'coop.ini') -Force
    }
    if (Test-Path -LiteralPath $botPath) {
        Copy-Item -LiteralPath $botPath -Destination (Join-Path $mTools 'coop-bot.exe') -Force
    }
    foreach ($ps in @('launch-coop.ps1', 'clone-save.ps1', 'cleanup-larp-folder.ps1', 'build-release-packs.ps1', 'gta6-launcher.ps1')) {
        $src = Join-Path $binDir $ps
        if (Test-Path -LiteralPath $src) {
            Copy-Item -LiteralPath $src -Destination (Join-Path $mBin $ps) -Force
        }
    }
    Copy-Item -LiteralPath (Join-Path $Root 'Play-GTA6.cmd') -Destination (Join-Path $stageMod 'Play-GTA6.cmd') -Force

    # Bundle Host's Story Save (data-coop\7952987A\saves\, ~934 KB) as default Co-op story world
    # so joining friends have Lucia at the house + matching story/wardrobe unlocks immediately!
    $hostSaveSrc = Join-Path (Join-Path (Join-Path $Root 'data-coop') '7952987A') 'saves'
    if (-not (Test-Path -LiteralPath $hostSaveSrc)) {
        $hostSaveSrc = Join-Path (Join-Path (Join-Path $Root 'data') '7952987A') 'saves'
    }
    if (Test-Path -LiteralPath $hostSaveSrc) {
        $mHostSave = Join-Path (Join-Path (Join-Path $stageMod 'host-save') '7952987A') 'saves'
        New-Item -ItemType Directory -Force $mHostSave | Out-Null
        Copy-Item -Path (Join-Path $hostSaveSrc '*') -Destination $mHostSave -Recurse -Force
        Write-Host "  Bundled Host Story Save from: $hostSaveSrc"
    }

    $modZip = Join-Path $distDir 'larp-coop-mod-pack.zip'
    if (Test-Path -LiteralPath $modZip) { Remove-Item -LiteralPath $modZip -Force }
    Compress-Archive -Path (Join-Path $stageMod '*') -DestinationPath $modZip -Force
    Write-Host "Built Google Drive Mod Pack: $modZip ($([Math]::Round((Get-Item $modZip).Length / 1KB, 1)) KB)"

    # === 2. Build dist\GTA6-Coop-Launcher.exe (single standalone EXE!) + dist\GTA6-Coop-Launcher.zip ===
    $lBin  = Join-Path $stageLch 'bin'
    $lMods = Join-Path $stageLch 'mods'
    New-Item -ItemType Directory -Force $lBin, $lMods | Out-Null

    $lchExe = Join-Path $Root 'GTA6-Coop-Launcher.exe'
    if (Test-Path -LiteralPath $lchExe) {
        $distExe = Join-Path $distDir 'GTA6-Coop-Launcher.exe'
        Copy-Item -LiteralPath $lchExe -Destination $distExe -Force
        Copy-Item -LiteralPath $lchExe -Destination (Join-Path $stageLch 'GTA6-Coop-Launcher.exe') -Force
        Write-Host "Built Standalone Launcher EXE: $distExe ($([Math]::Round((Get-Item $distExe).Length / 1KB, 1)) KB)"
    }

    Copy-Item -LiteralPath (Join-Path $Root 'Play-GTA6.cmd') -Destination (Join-Path $stageLch 'Play-GTA6.cmd') -Force
    foreach ($ps in @('gta6-launcher.ps1', 'launch-coop.ps1', 'clone-save.ps1', 'cleanup-larp-folder.ps1')) {
        $src = Join-Path $binDir $ps
        if (Test-Path -LiteralPath $src) {
            Copy-Item -LiteralPath $src -Destination (Join-Path $lBin $ps) -Force
        }
    }
    if (Test-Path -LiteralPath $kitIni) {
        Copy-Item -LiteralPath $kitIni -Destination (Join-Path $lMods 'coop.ini') -Force
    }
    $srcIni = Join-Path $Root 'mod-source.ini'
    if (Test-Path -LiteralPath $srcIni) {
        # Keep the Drive URL, force larp_channel = auto so friend's GPU (NVIDIA or AMD) is auto-detected!
        $lines = Get-Content -LiteralPath $srcIni | ForEach-Object {
            if ($_ -match '^\s*larp_channel\s*=') { 'larp_channel = auto' } else { $_ }
        }
        Set-Content -LiteralPath (Join-Path $stageLch 'mod-source.ini') -Value $lines -Encoding ASCII
    }
    $aiDoc = Join-Path $kitDir 'INSTALL_FOR_AI.md'
    if (Test-Path -LiteralPath $aiDoc) {
        Copy-Item -LiteralPath $aiDoc -Destination (Join-Path $stageLch 'INSTALL_FOR_AI.md') -Force
    }

    $launcherZip = Join-Path $distDir 'GTA6-Coop-Launcher.zip'
    if (Test-Path -LiteralPath $launcherZip) { Remove-Item -LiteralPath $launcherZip -Force }
    Compress-Archive -Path (Join-Path $stageLch '*') -DestinationPath $launcherZip -Force
    Write-Host "Built Friend Auto-Launcher Zip: $launcherZip ($([Math]::Round((Get-Item $launcherZip).Length / 1KB, 1)) KB)"

    Start-Process explorer.exe $distDir
} finally {
    Remove-Item -LiteralPath $stageMod, $stageLch -Recurse -Force -ErrorAction SilentlyContinue
}
