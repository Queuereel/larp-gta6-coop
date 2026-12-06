# Launches larp using an isolated save/data profile (default: data-coop\) while sharing
# the main shader/pipeline cache (cache\) so no 20-30 minute shader re-translation is needed.
# Your main playthrough in data\ is never touched.
param(
    [string]$Slot = 'coop',
    [string]$PlayerName = '',
    [switch]$Intro,
    [switch]$SeriesS,
    [int]$PipelineWaitMs = 0,
    [switch]$NoAutoClone,
    [switch]$NoHostSaveSync,
    # Fail-safe: start the same profile with the co-op mod switched off (LARP_NO_MODS=1).
    # Use it when the mod crashes the game or breaks the screen.
    [switch]$SafeMode
)
$ErrorActionPreference = 'Stop'

$bin  = $PSScriptRoot
$here = Split-Path -Parent $bin
$logs = Join-Path $here 'logs'
New-Item -ItemType Directory -Force $logs | Out-Null
$errReportFile = Join-Path $logs 'last-launch-error.txt'
if (Test-Path -LiteralPath $errReportFile) {
    Remove-Item -LiteralPath $errReportFile -Force -ErrorAction SilentlyContinue
}

function Fail-And-Pause([string]$Message, [string]$LogFile = '') {
    Write-Host ''
    Write-Host '============================================================' -ForegroundColor Red
    Write-Host '  GTA VI CO-OP LAUNCH FAILED' -ForegroundColor Red
    Write-Host '============================================================' -ForegroundColor Red
    Write-Host $Message -ForegroundColor Yellow

    $details = [System.Collections.Generic.List[string]]::new()
    $details.Add($Message)
    if ($LogFile -and (Test-Path -LiteralPath $LogFile)) {
        Write-Host ''
        Write-Host "--- Last lines of $LogFile ---" -ForegroundColor Cyan
        $tail = Get-Content -LiteralPath $LogFile -Tail 25 -ErrorAction SilentlyContinue
        foreach ($l in $tail) {
            Write-Host $l
            $details.Add($l)
        }
    }
    try {
        [System.IO.File]::WriteAllLines($errReportFile, $details, [System.Text.UTF8Encoding]::new($false))
    } catch {}
    Write-Host ''
    Read-Host 'Press Enter to close this window' | Out-Null
}

try {
    if ($Slot -notmatch '^[a-zA-Z0-9_-]+$' -or $Slot -eq 'main') {
        throw "Invalid slot name '$Slot'. Use letters, numbers, '-' or '_' (not 'main')."
    }

    $gameFile = Join-Path $here 'game-dir.txt'
    if (-not (Test-Path -LiteralPath $gameFile)) {
        throw 'game-dir.txt is missing! Open GTA6-Coop-Launcher.exe and pick game_scarlett_master.exe first.'
    }
    $gameDir = (Get-Content -LiteralPath $gameFile -TotalCount 1 -Encoding UTF8).Trim()
    $title = Join-Path $gameDir 'game_scarlett_master.exe'
    if (-not (Test-Path -LiteralPath $title)) {
        throw "game_scarlett_master.exe not found at: $title`r`nOpen GTA6-Coop-Launcher.exe and click Browse EXE... to select it."
    }

    $larpExe = Join-Path $bin 'larp.exe'
    if (-not (Test-Path -LiteralPath $larpExe)) {
        throw "bin\larp.exe not found! Open GTA6-Coop-Launcher.exe and click FIX & INSTALL EVERYTHING."
    }

    # Auto-seed isolated co-op profile on first launch:
    # Prefer the bundled Host Story Save (tools\host-save\7952987A\saves\) so both players share
    # the Host's exact story progression (e.g., Lucia unlocked at the house + matching wardrobe).
    $profileDataDir = Join-Path $here ("data-$Slot")
    $profileTitle   = Join-Path $profileDataDir '7952987A'
    $profileSaves   = Join-Path $profileTitle 'saves'
    if (-not $NoAutoClone -and -not (Test-Path -LiteralPath $profileSaves)) {
        $bundledHostSave = Join-Path (Join-Path (Join-Path (Join-Path $here 'tools') 'host-save') '7952987A') 'saves'
        if (Test-Path -LiteralPath $bundledHostSave) {
            Write-Host "Seeding data-$Slot\ with Host's default story save (Lucia & unlocks synced)..." -ForegroundColor Cyan
            New-Item -ItemType Directory -Force $profileSaves | Out-Null
            Copy-Item -Path (Join-Path $bundledHostSave '*') -Destination $profileSaves -Recurse -Force
        } else {
            $cloneScript = Join-Path $bin 'clone-save.ps1'
            if (Test-Path -LiteralPath $cloneScript) {
                try {
                    Write-Host "Profile 'data-$Slot' has no saves yet - attempting to clone main save..."
                    & $cloneScript -Slot $Slot
                } catch {
                    Write-Host "[INFO] No Singleplayer save found yet — starting fresh in data-$Slot\." -ForegroundColor Cyan
                }
            }
        }
    }

    # Joiner: always continue the Host's story. Download the Host's current story save from the
    # Host's running game and install it into data-$Slot\ before starting. Your previous co-op
    # saves go to backups\host-sync-*; your own graphics/controls settings are kept.
    # Skip with -NoHostSaveSync or `sync_host_save = off` in mods\coop.ini.
    $coopIni = Join-Path (Join-Path $here 'mods') 'coop.ini'
    $coop = @{}
    if (Test-Path -LiteralPath $coopIni) {
        foreach ($line in Get-Content -LiteralPath $coopIni) {
            $t = ($line -replace '[;#].*$', '').Trim()
            if ($t -match '^([^=]+)=(.*)$') { $coop[$Matches[1].Trim().ToLowerInvariant()] = $Matches[2].Trim() }
        }
    }
    if ($SafeMode) {
        Write-Host ''
        Write-Host 'SAFE START: the co-op mod is OFF for this session (no F5 menu, no Player 2).' -ForegroundColor Yellow
    }
    if (-not $SafeMode -and -not $NoHostSaveSync -and $coop['role'] -eq 'join' -and $coop['host'] -and $coop['sync_host_save'] -ne 'off') {
        $bot = Join-Path (Join-Path $here 'tools') 'coop-bot.exe'
        $syncLog = Join-Path $logs 'host-save-sync.log'
        if (Test-Path -LiteralPath $bot) {
            Write-Host ''
            Write-Host "Syncing story progress from the Host ($($coop['host']))..." -ForegroundColor Cyan
            $token = if ($coop['token']) { $coop['token'] } else { 'coop-dev-1234' }
            $code = 99
            Set-Content -LiteralPath $syncLog -Value "[$(Get-Date -Format s)] host save sync" -Encoding UTF8
            $prevEap = $ErrorActionPreference
            $ErrorActionPreference = 'Continue'
            try {
                & $bot --fetch-host-save --target $coop['host'] --token $token --data-dir $profileDataDir --backup-dir (Join-Path $here 'backups') --wait 45 2>&1 |
                    ForEach-Object { $l = "$_"; Add-Content -LiteralPath $syncLog -Value $l -Encoding UTF8; $l } | Out-Host
                $code = $LASTEXITCODE
            } catch {
                "$_" | Out-File -FilePath $syncLog -Append -Encoding utf8
            } finally {
                $ErrorActionPreference = $prevEap
            }
            switch ($code) {
                0 { Write-Host 'Story progress synced with the Host.' -ForegroundColor Green }
                3 { Write-Host "[WARN] The Host's game did not answer (the Host must be in-game first). Using your last co-op save." -ForegroundColor Yellow }
                4 { Write-Host '[WARN] The Host refused the request (check token / game version). Using your last co-op save.' -ForegroundColor Yellow }
                default { Write-Host "[WARN] Story sync failed (code $code, see logs\host-save-sync.log). Using your last co-op save." -ForegroundColor Yellow }
            }
        } else {
            Write-Host '[WARN] tools\coop-bot.exe is missing - cannot sync the Host''s story save.' -ForegroundColor Yellow
        }
    }

    # Read options.ini identically to bin\launch.ps1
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
    if (Test-Path -LiteralPath $ini) {
        foreach ($line in Get-Content -LiteralPath $ini) {
            $t = ($line -replace '[;#].*$', '').Trim()
            if (-not $t) { continue }
            $k, $v = $t -split '=', 2 | ForEach-Object { $_.Trim().ToLowerInvariant() }
            if ($null -ne $v -and $opt.ContainsKey($k)) { $opt[$k] = $v }
        }
    }

    # Clear inherited LARP_* variables and configure isolated profile environment
    Get-ChildItem env:LARP_* | ForEach-Object { Remove-Item "env:$($_.Name)" }
    $env:LARP_CACHE_DIR   = Join-Path $here 'cache'
    $env:LARP_DATA_DIR    = $profileDataDir
    $env:LARP_MOD_PROFILE = $Slot
    if ($PlayerName -and $PlayerName.Trim()) {
        $env:LARP_COOP_PLAYER_NAME = $PlayerName.Trim()
    }
    $env:LARP_FRAME_RATE  = $opt['frame_rate']
    $env:LARP_DLSS_PATH   = Join-Path $bin 'dlss'
    $env:LARP_FSR_PATH    = Join-Path $bin 'fsr'
    $env:LARP_DISPLAY_MODE = 'borderless-fullscreen'  # fill the whole monitor, no window frame
    if ($SafeMode) { $env:LARP_NO_MODS = '1' }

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
    Write-Host "options: $($opt['frame_rate']) fps, stream_budget=$($opt['stream_budget'])$(if ($PipelineWaitMs -gt 0) { ", pipeline_wait=${PipelineWaitMs}ms" } else { '' })"
    Write-Host "log:     $log"

    $p = Start-Process -FilePath $larpExe -ArgumentList $args_ -NoNewWindow -PassThru `
        -RedirectStandardOutput $log -RedirectStandardError "$log.err"
    $null = $p.Handle
    $p.WaitForExit()
    if (Test-Path -LiteralPath "$log.err") {
        Get-Content -LiteralPath "$log.err" | Add-Content -LiteralPath $log
        Remove-Item -LiteralPath "$log.err" -Force -ErrorAction SilentlyContinue
    }
    Write-Host "exit $($p.ExitCode)"
    # Lets the launcher suggest Safe Start after a crash.
    Set-Content -LiteralPath (Join-Path $logs 'last-session.ini') -Encoding ASCII -Value @(
        "slot = $Slot",
        "safe_mode = $(if ($SafeMode) { 'on' } else { 'off' })",
        "exit_code = $($p.ExitCode)",
        "ended = $(Get-Date -Format s)"
    )
    if ($p.ExitCode -ne 0) {
        Fail-And-Pause "larp.exe exited with code $($p.ExitCode). Check details below (common cause: wrong game_scarlett_master.exe build/hash, or missing Visual C++ / GPU driver)." $log
    }
    exit $p.ExitCode
} catch {
    Fail-And-Pause $_.Exception.Message ''
    exit 1
}
