# Connects coop-bot.exe (live in-world Player 2 bot with its own car, wallet, & storage)
# to coop_mod.dll running inside series-x-coop.cmd.
param(
    [ValidateSet('follow', 'showcase', 'orbit', 'walk', 'drive')]
    [string]$Mode = 'follow',
    [ValidateSet('npc', 'jason', 'lucia')]
    [string]$Char = 'npc',
    [string]$Ped = 's_m_x_aa_privatesecurityhighend_00',
    [string]$Car = 'comet7',
    [int]$Latency = 0,
    [int]$Jitter = 0,
    [int]$Loss = 0,
    [string]$Target = ''
)
$ErrorActionPreference = 'Stop'

$bin  = $PSScriptRoot
$here = Split-Path -Parent $bin
$bot  = Join-Path (Join-Path $here 'tools') 'coop-bot.exe'
if (-not (Test-Path $bot)) { $bot = Join-Path $here 'coop-bot.exe' }
if (-not (Test-Path $bot)) {
    Write-Host 'coop-bot.exe not built yet! Run build-coop-mod.cmd first.' -ForegroundColor Yellow
    exit 1
}

$ini   = Join-Path (Join-Path $here 'mods') 'coop.ini'
$port  = '27960'
$token = 'coop-dev-1234'
if (Test-Path $ini) {
    foreach ($line in Get-Content $ini) {
        $t = ($line -replace '[;#].*$', '').Trim()
        if ($t -match '^(?i)listen_port\s*=\s*(\d+)$') { $port = $Matches[1] }
        if ($t -match '^(?i)token\s*=\s*(.+)$') { $token = $Matches[1].Trim() }
    }
}

if (-not $Target) { $Target = "127.0.0.1:$port" }

$botArgs = @('--bot', '--target', $Target, '--token', $token, '--mode', $Mode, '--ped', $Ped, '--car', $Car)
if ($Char -ne 'npc') { $botArgs += @('--char', $Char) }
if ($Latency -gt 0) { $botArgs += @('--latency', "$Latency") }
if ($Jitter  -gt 0) { $botArgs += @('--jitter',  "$Jitter") }
if ($Loss    -gt 0) { $botArgs += @('--loss',    "$Loss") }

& $bot @botArgs
exit $LASTEXITCODE
