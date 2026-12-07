# GPU-agnostic isolated co-op launcher for both NVIDIA (gamingwithhomie/larp) and AMD (larp-amd).
# Isolates saves/storage/settings into data-<Slot>\ while sharing the local GPU shader cache.
param(
    [string]$Slot = 'coop',
    [switch]$Intro,
    [switch]$SeriesS,
    [int]$PipelineWaitMs = 0,
    [switch]$NoAutoClone
)
$ErrorActionPreference = 'Stop'

if ($Slot -notmatch '^[a-zA-Z0-9_-]+$' -or $Slot -eq 'main') {
    throw "Invalid slot name '$Slot'. Use letters, numbers, '-' or '_' (not 'main')."
}

$bin  = $PSScriptRoot
$here = Split-Path -Parent $bin

$gameFile = Join-Path $here 'game-dir.txt'
if (-not (Test-Path $gameFile)) { throw 'no game-dir.txt: run configure.cmd first' }
$gameDir = (Get-Content $gameFile -TotalCount 1).Trim()
$title = Join-Path $gameDir 'game_scarlett_master.exe'
if (-not (Test-Path $title)) { throw "no game at ${title}: run configure.cmd again" }

# Auto-seed the isolated profile from main save on first launch if empty
$profileDataDir = Join-Path $here ("data-$Slot")
$profileTitle   = Join-Path $profileDataDir '7952987A'
$profileSaves   = Join-Path $profileTitle 'saves'
if (-not $NoAutoClone -and -not (Test-Path $profileSaves)) {
    Write-Host "Profile 'data-$Slot' has no saves yet - cloning main save first..."
    & (Join-Path $bin 'clone-save.ps1') -Slot $Slot
}

# Read options.ini if present (unknown keys from newer/forked releases are safely ignored)
$ini = Join-Path $here 'options.ini'
$opt = @{
    frame_rate      = '60'
    stream_budget   = 'default'
    wave_lanes      = 'default'
    darner_mouse    = 'off'
    fsr_fg_version  = 'default'
    gpu_debug       = 'off'
    mesh_counts     = 'default'
    heap_first_lane = 'default'
    audio_gain      = 'default'
    audio_reverb    = 'on'
    byte_views      = 'default'
    shader_replace  = 'on'
    pipeline_wait   = 'default'
    cpu_cores       = 'default'
}
if (Test-Path $ini) {
    foreach ($line in Get-Content $ini) {
        $t = ($line -replace '[;#].*$', '').Trim()
        if (-not $t) { continue }
        $k, $v = $t -split '=', 2 | ForEach-Object { $_.Trim().ToLowerInvariant() }
        if ($null -ne $v -and $opt.ContainsKey($k)) { $opt[$k] = $v }
    }
}

# Reuse portable cache\ if present (or if standard launch.ps1 uses it), else %LOCALAPPDATA%\larp\cache
$localCache = Join-Path $here 'cache'
$appDataCache = Join-Path (Join-Path $env:LOCALAPPDATA 'larp') 'cache'
$cacheDir = if ((Test-Path $localCache) -or -not (Test-Path $appDataCache)) { $localCache } else { $appDataCache }

# Clear inherited LARP_* variables and configure isolated profile environment
Get-ChildItem env:LARP_* | ForEach-Object { Remove-Item "env:$($_.Name)" }
$env:LARP_CACHE_DIR   = $cacheDir
$env:LARP_DATA_DIR    = $profileDataDir
$env:LARP_MOD_PROFILE = $Slot
$env:LARP_FRAME_RATE  = $opt['frame_rate']
$env:LARP_DLSS_PATH   = Join-Path $bin 'dlss'
$env:LARP_FSR_PATH    = Join-Path $bin 'fsr'

if ($opt['wave_lanes'] -ne 'default') { $env:LARP_HOST_MAX_WAVE = $opt['wave_lanes'] }
if ($opt['darner_mouse'] -eq 'on') { $env:LARP_MNK = '1' }
if ($opt['fsr_fg_version'] -ne 'default') { $env:LARP_FSR_FG_VERSION = $opt['fsr_fg_version'] }
if ($opt['gpu_debug'] -eq 'on') { $env:LARP_D3D12_DRED = '1' }
if ($opt['mesh_counts'] -eq 'exact') { $env:LARP_MESH_COUNTS = 'exact' }
if ($opt['heap_first_lane'] -eq 'on') { $env:LARP_HEAP_FIRST_LANE = '1' }
if ($opt['heap_first_lane'] -eq 'off') { $env:LARP_HEAP_FIRST_LANE = '0' }
if ($opt['audio_gain'] -ne 'default') { $env:LARP_DSP_GAIN = $opt['audio_gain'] }
if ($opt['audio_reverb'] -eq 'off') { $env:LARP_DSP_CONVOLVE = '0' }
if ($opt['byte_views'] -eq 'off') { $env:LARP_BYTE_VIEWS = '0' }
if ($opt['shader_replace'] -eq 'off') { $env:LARP_SHADER_REPLACE = '0' }
if ($opt['cpu_cores'] -ne 'default') { $env:LARP_CORES = $opt['cpu_cores'] }
if ($PipelineWaitMs -gt 0) {
    $env:LARP_PIPELINE_WAIT_MS = "$PipelineWaitMs"
} elseif ($opt['pipeline_wait'] -match '^[1-9][0-9]*$') {
    $env:LARP_PIPELINE_WAIT_MS = $opt['pipeline_wait']
}

$logs = Join-Path $here 'logs'
New-Item -ItemType Directory -Force $env:LARP_CACHE_DIR, $env:LARP_DATA_DIR, $logs | Out-Null
$log = Join-Path $logs ("play-$Slot.log")

Set-Location $here
$args_ = @('run', "`"$title`"", '--execute')
if ($SeriesS) { $args_ += @('--console', 'series-s') }
if ($opt['stream_budget'] -ne 'default') { $args_ += @('--stream-budget', $opt['stream_budget']) }
$args_ += '--'
if (-not $Intro) { $args_ += '-skipToIIS' }

Write-Host "profile: data-$Slot (shared cache: $($env:LARP_CACHE_DIR))"
Write-Host "game:    $title, as an Xbox Series $(if ($SeriesS) { 'S' } else { 'X' })"
Write-Host "options: $($opt['frame_rate']) fps, stream_budget=$($opt['stream_budget'])"
Write-Host "log:     $log"

$p = Start-Process -FilePath (Join-Path $bin 'larp.exe') -ArgumentList $args_ -NoNewWindow -PassThru `
    -RedirectStandardOutput $log -RedirectStandardError "$log.err"
$null = $p.Handle
$p.WaitForExit()
if (Test-Path "$log.err") {
    Get-Content "$log.err" | Add-Content $log
    Remove-Item -LiteralPath "$log.err"
}
Write-Host "exit $($p.ExitCode)"
exit $p.ExitCode
