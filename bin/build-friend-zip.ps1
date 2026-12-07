# Packages a turnkey larp + 2-Player Co-op zip for your friend (NVIDIA or AMD):
#   - Clean larp runtime (bin\larp.exe, bin\dlss\, bin\fsr\, configure.cmd, neutral options.ini)
#   - Compiled mods\coop_mod.dll (with F5 Connect/Disconnect Menu, Jason/Lucia, Clothes, Host P2 Saves)
#   - Isolated co-op launchers (series-x-coop.cmd, series-s-coop.cmd, clone-save-to-coop.cmd)
#   - coop-bot.exe + INSTALL_FOR_AI.md
#
# NEVER includes copyrighted game files, AMD shader cache (cache\), logs\, game-dir.txt, or your personal saves.
param(
    [switch]$IncludeCoopSave,
    [switch]$CoopOnly,
    [string]$OutName = 'larp-coop-bundle.zip'
)
$ErrorActionPreference = 'Stop'

$bin  = $PSScriptRoot
$here = Split-Path -Parent $bin
$kit  = Join-Path $here 'coop-friend-kit'
if (-not (Test-Path $kit)) { throw "Missing kit folder at $kit" }

$dist  = Join-Path $here 'dist'
$stage = Join-Path $env:TEMP ('larp-coop-bundle-' + [guid]::NewGuid().ToString('n'))
New-Item -ItemType Directory -Force $dist, $stage | Out-Null

try {
    # 1. Bundle clean larp runtime (unless -CoopOnly is passed)
    if (-not $CoopOnly) {
        $stageBin = Join-Path $stage 'bin'
        New-Item -ItemType Directory -Force $stageBin | Out-Null

        $binFiles = @('larp.exe', 'configure.ps1', 'launch.ps1', 'launcher.ps1')
        foreach ($f in $binFiles) {
            $src = Join-Path $bin $f
            if (Test-Path $src) {
                Copy-Item -LiteralPath $src -Destination (Join-Path $stageBin $f) -Force
            }
        }
        foreach ($sub in @('dlss', 'fsr')) {
            $subSrc = Join-Path $bin $sub
            if (Test-Path $subSrc) {
                Copy-Item -LiteralPath $subSrc -Destination (Join-Path $stageBin $sub) -Recurse -Force
            }
        }

        $rootFiles = @('configure.cmd', 'series-x.cmd', 'series-s.cmd', 'launcher.cmd', 'BUILD.txt', 'README.txt')
        foreach ($f in $rootFiles) {
            $src = Join-Path $here $f
            if (Test-Path $src) {
                Copy-Item -LiteralPath $src -Destination (Join-Path $stage $f) -Force
            }
        }

        # Write a clean, GPU-neutral options.ini (never inherit AMD-specific fsr_fg_version or wave_lanes!)
        $neutralIni = @"
; Neutral cross-GPU larp options (safe for NVIDIA & AMD).
; Run configure.cmd first to point at your local game_scarlett_master.exe folder.
frame_rate = 60
stream_budget = default
wave_lanes = default
darner_mouse = off
fsr_fg_version = default
gpu_debug = off
heap_first_lane = default
"@
        Set-Content -LiteralPath (Join-Path $stage 'options.ini') -Value $neutralIni -Encoding ASCII
        Write-Host "Included clean larp runtime (bin\larp.exe + dlss/fsr + configure.cmd + neutral options.ini)" -ForegroundColor Cyan
    }

    # 2. Overlay co-op friend kit (launch-coop.ps1, clone-save.ps1, series-x-coop.cmd, mods\coop.ini, INSTALL_FOR_AI.md)
    Copy-Item -Path (Join-Path $kit '*') -Destination $stage -Recurse -Force

    # 3. Bundle compiled mods\coop_mod.dll and coop-bot.exe
    $dll = Join-Path (Join-Path $here 'mods') 'coop_mod.dll'
    if (Test-Path $dll) {
        $stageMods = Join-Path $stage 'mods'
        New-Item -ItemType Directory -Force $stageMods | Out-Null
        Copy-Item -LiteralPath $dll -Destination (Join-Path $stageMods 'coop_mod.dll') -Force
        Write-Host "Included compiled mods\coop_mod.dll (v3 with F5 Menu)" -ForegroundColor Green
    } else {
        Write-Host "WARNING: mods\coop_mod.dll not built yet! Run build-coop-mod.cmd first." -ForegroundColor Yellow
    }

    $bot = Join-Path $here 'coop-bot.exe'
    if (Test-Path $bot) {
        Copy-Item -LiteralPath $bot -Destination (Join-Path $stage 'coop-bot.exe') -Force
        Write-Host "Included coop-bot.exe" -ForegroundColor Green
    }

    # 4. Optional starter save
    if ($IncludeCoopSave) {
        $coopSaves = Join-Path (Join-Path (Join-Path $here 'data-coop') '7952987A') 'saves'
        if (-not (Test-Path $coopSaves)) {
            throw "No cloned co-op save found at $coopSaves — run clone-save-to-coop.cmd first."
        }
        $starterDir = Join-Path $stage 'starter-save'
        New-Item -ItemType Directory -Force $starterDir | Out-Null
        Copy-Item -LiteralPath $coopSaves -Destination (Join-Path $starterDir 'saves') -Recurse -Force
        Write-Host "Included starter-save\saves from data-coop"
    }

    $zipPath = Join-Path $dist $OutName
    if (Test-Path $zipPath) { Remove-Item -LiteralPath $zipPath -Force }
    Compress-Archive -Path (Join-Path $stage '*') -DestinationPath $zipPath -Force

    Write-Host ""
    Write-Host "Built turnkey friend zip:" -ForegroundColor Green
    Write-Host "  $zipPath"
    Write-Host ""
    Write-Host "Your friend just needs to:" -ForegroundColor Cyan
    Write-Host "  1. Unzip anywhere (or hand the zip to their AI to merge into their existing larp)"
    Write-Host "  2. Run configure.cmd (point at their own GTA VI folder)"
    Write-Host "  3. Run series-x-coop.cmd -> press F5 -> Connection -> Paste Host Invite -> Connect!"
    Start-Process explorer.exe "/select,`"$zipPath`""
} finally {
    Remove-Item -LiteralPath $stage -Recurse -Force -ErrorAction SilentlyContinue
}
