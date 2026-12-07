# Unified GTA VI Launcher for larp + 2-Player Co-op (NVIDIA & AMD)
# - 1-click swap between Singleplayer (data\, mod dormant) and Online Co-op (data-coop\, F5 menu + Name HUD)
# - Self-downloads official larp from GitHub (NVIDIA or AMD) AND Co-op Mod from Google Drive automatically
# - Live 2-way integration with coop_mod.dll (real-time status, ping, invite copy/paste, live rename & controls)
# - Update check against the project's GitHub releases, with backup + roll back
# - Safe Start fail-safe (co-op profile with the mod switched off) and debug toggles
param(
    [string]$Root = (Split-Path -Parent $PSScriptRoot)
)
$ErrorActionPreference = 'Stop'
$Root = $Root.TrimEnd('\', '/')

[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
[System.Windows.Forms.Application]::EnableVisualStyles()

$EXPECTED_SHA256 = 'B99F876B74D4A77F03AF5F878223B27BD647B5C35A79D5DECD9F716504239E93'

function Join-Multi([string[]]$Parts) {
    $p = $Parts[0]
    for ($i = 1; $i -lt $Parts.Length; $i++) {
        $p = Join-Path $p $Parts[$i]
    }
    $p
}

$binDir       = Join-Path $Root 'bin'
$modsDir      = Join-Path $Root 'mods'
$toolsDir     = Join-Path $Root 'tools'
$logsDir      = Join-Path $Root 'logs'
$optionsIni   = Join-Path $Root 'options.ini'
$coopIni      = Join-Path $modsDir 'coop.ini'
$sourceIni    = Join-Path $Root 'mod-source.ini'
$stateIni     = Join-Path $Root 'launcher-state.ini'
$gameDirFile  = Join-Path $Root 'game-dir.txt'
$statusJson   = Join-Path $logsDir 'coop-status.json'
$cmdFile      = Join-Path $logsDir 'coop-cmd.txt'
$launchErrFile = Join-Path $logsDir 'last-launch-error.txt'
$lastSessionIni = Join-Path $logsDir 'last-session.ini'
$updatesIni   = Join-Path $Root 'launcher-updates.ini'
$backupsDir   = Join-Path $Root 'backups'

# --- Update source (this project's GitHub releases) ---
# The newest release's larp-coop-mod-pack.zip (+ GTA6-Coop-Launcher.exe) is installed on request
# (or automatically if enabled); a backup is always made first and "Roll Back" restores it.
# Keep LAUNCHER_EDITION equal to the release tag this launcher is published in.
$LAUNCHER_EDITION = 'v4.1.1'
$BASE_RELEASE_TAG = 'v4.0.0'
$UPDATE_REPO      = 'marcuslennander-svg/larp-gta6-coop'
# LARP_COOP_UPDATE_API may point at another URL or a local JSON file (used for testing).
$updateApi = if ($env:LARP_COOP_UPDATE_API) { $env:LARP_COOP_UPDATE_API } else { "https://api.github.com/repos/$UPDATE_REPO/releases/latest" }
# Set by GTA6-Coop-Launcher.exe so an update can replace the exe that started us.
$launcherExe = $env:LARP_COOP_LAUNCHER_EXE

New-Item -ItemType Directory -Force $binDir, $modsDir, $logsDir | Out-Null

# --- Hardware detection ---
$card = try {
    Get-CimInstance Win32_VideoController | Where-Object { $_.Name -notmatch 'Basic|Virtual|Remote|Microsoft' } | Select-Object -First 1
} catch { $null }
$gpuName   = if ($card) { $card.Name } else { 'Unknown GPU' }
$gpuDriver = if ($card) { $card.DriverVersion } else { '' }
$isNvidia  = $gpuName -match 'NVIDIA|GeForce|RTX|GTX|Quadro'
$isAmd     = $gpuName -match 'AMD|Radeon'
$gpuVendor = if ($isNvidia) { 'NVIDIA' } elseif ($isAmd) { 'AMD' } else { 'Other' }

# --- Helpers ---
function Read-SimpleIni([string]$Path) {
    $map = @{}
    if (Test-Path -LiteralPath $Path) {
        foreach ($line in Get-Content -LiteralPath $Path) {
            $t = ($line -replace '[;#].*$', '').Trim()
            if (-not $t -or ($t.StartsWith('[') -and $t.EndsWith(']'))) { continue }
            $kv = $t -split '=', 2
            if ($kv.Count -eq 2) {
                $map[$kv[0].Trim().ToLowerInvariant()] = $kv[1].Trim()
            }
        }
    }
    $map
}

function Write-KeyValuesPreserving([string]$Path, [hashtable]$Values) {
    # Build the list by hand: casting Get-Content output gives a fixed-size list on PS 5.1,
    # and .Add() for a key that is not in the file yet would throw.
    $lines = [System.Collections.Generic.List[string]]::new()
    if (Test-Path -LiteralPath $Path) {
        foreach ($l in @(Get-Content -LiteralPath $Path)) { $lines.Add([string]$l) }
    }
    foreach ($k in $Values.Keys) {
        $set = "$k = $($Values[$k])"
        $at = -1
        for ($i = 0; $i -lt $lines.Count; $i++) {
            if ($lines[$i] -match "^\s*$([regex]::Escape($k))\s*=") { $at = $i; break }
        }
        if ($at -ge 0) { $lines[$at] = $set } else { $lines.Add($set) }
    }
    Set-Content -LiteralPath $Path -Value $lines -Encoding ASCII
}

function Sanitize-PlayerName([string]$Raw, [string]$Fallback = 'Player') {
    if (-not $Raw) { return $Fallback }
    $clean = ($Raw -replace '[;#=\|"\\/]', '') -replace '[\x00-\x1F\x7F]', ''
    $clean = ($clean -replace '\s+', ' ').Trim()
    if ($clean.Length -gt 24) { $clean = $clean.Substring(0, 24).Trim() }
    if (-not $clean) { return $Fallback }
    $clean
}

function Extract-DriveFileId([string]$InputText) {
    $s = $InputText.Trim()
    if (-not $s -or $s -match 'PASTE_GOOGLE_DRIVE') { return $null }
    if ($s -match '/file/d/([a-zA-Z0-9_-]{15,})') { return $Matches[1] }
    if ($s -match '[?&]id=([a-zA-Z0-9_-]{15,})') { return $Matches[1] }
    if ($s -match '^[a-zA-Z0-9_-]{15,}$') { return $s }
    $null
}

function Find-BotExe {
    $a = Join-Path $toolsDir 'coop-bot.exe'
    $b = Join-Path $Root 'coop-bot.exe'
    if (Test-Path -LiteralPath $a) { return $a }
    if (Test-Path -LiteralPath $b) { return $b }
    $null
}

function Get-LocalLanIp {
    try {
        $ip = [System.Net.Dns]::GetHostAddresses([System.Net.Dns]::GetHostName()) |
            Where-Object { $_.AddressFamily -eq [System.Net.Sockets.AddressFamily]::InterNetwork -and -not [System.Net.IPAddress]::IsLoopback($_) } |
            Select-Object -First 1
        if ($ip) { return $ip.IPAddressToString }
    } catch {}
    '127.0.0.1'
}

# --- Load current configs ---
$opt    = Read-SimpleIni $optionsIni
$coop   = Read-SimpleIni $coopIni
$srcCfg = Read-SimpleIni $sourceIni
$stCfg  = Read-SimpleIni $stateIni

function Get-Val([hashtable]$H, [string]$K, [string]$Def) {
    if ($H.ContainsKey($K) -and $H[$K]) { $H[$K] } else { $Def }
}

$defaultUser = Sanitize-PlayerName $env:USERNAME 'Player'
$initRole    = Get-Val $coop 'role' 'host'
$initName    = Sanitize-PlayerName (Get-Val $coop 'player_name' $(if ($initRole -eq 'join') { $defaultUser } else { 'Host' })) $defaultUser
$initAuto    = Get-Val $coop 'auto_connect' $(if ($initRole -eq 'host') { 'on' } else { 'on' })
$initHud     = Get-Val $coop 'show_hud_badge' 'on'
$updCfg      = Read-SimpleIni $updatesIni
$onValues    = @('on', 'true', '1', 'yes')

# --- Dark Theme Palette ---
$colBg       = [System.Drawing.Color]::FromArgb(16, 18, 26)
$colCard     = [System.Drawing.Color]::FromArgb(26, 29, 43)
$colHeader   = [System.Drawing.Color]::FromArgb(190, 36, 128)
$colCyan     = [System.Drawing.Color]::FromArgb(0, 178, 214)
$colGreen    = [System.Drawing.Color]::FromArgb(42, 168, 102)
$colAmber    = [System.Drawing.Color]::FromArgb(245, 188, 66)
$colRed      = [System.Drawing.Color]::FromArgb(224, 86, 98)
$colBtn      = [System.Drawing.Color]::FromArgb(44, 50, 72)
$colBtnLive  = [System.Drawing.Color]::FromArgb(32, 92, 118)
$colInput    = [System.Drawing.Color]::FromArgb(19, 22, 33)
$colText     = [System.Drawing.Color]::FromArgb(238, 242, 250)
$colMuted    = [System.Drawing.Color]::FromArgb(156, 166, 190)

$fontTitle   = New-Object System.Drawing.Font('Segoe UI', 14, [System.Drawing.FontStyle]::Bold)
$fontSec     = New-Object System.Drawing.Font('Segoe UI', 9.5, [System.Drawing.FontStyle]::Bold)
$fontMain    = New-Object System.Drawing.Font('Segoe UI', 9)
$fontBold    = New-Object System.Drawing.Font('Segoe UI', 9, [System.Drawing.FontStyle]::Bold)
$fontSmall   = New-Object System.Drawing.Font('Segoe UI', 8.2)
$fontPlay    = New-Object System.Drawing.Font('Segoe UI', 11, [System.Drawing.FontStyle]::Bold)
$fontMono    = New-Object System.Drawing.Font('Consolas', 8.5)

$form = New-Object System.Windows.Forms.Form
$form.Text = 'GTA VI — larp & 2-Player Co-op Launcher'
$form.StartPosition = 'CenterScreen'
$form.FormBorderStyle = 'FixedDialog'
$form.MaximizeBox = $false
$form.BackColor = $colBg
$form.ForeColor = $colText
$form.Font = $fontMain
$form.ClientSize = New-Object System.Drawing.Size(720, 916)
$form.AllowDrop = $true

# --- Header Banner ---
$hdr = New-Object System.Windows.Forms.Panel
$hdr.Location = New-Object System.Drawing.Point(0, 0)
$hdr.Size = New-Object System.Drawing.Size(720, 66)
$hdr.BackColor = $colHeader
$form.Controls.Add($hdr)

$lblTitle = New-Object System.Windows.Forms.Label
$lblTitle.Text = 'GTA VI  |  LARP + 2-PLAYER CO-OP LAUNCHER'
$lblTitle.Font = $fontTitle
$lblTitle.ForeColor = [System.Drawing.Color]::White
$lblTitle.Location = New-Object System.Drawing.Point(16, 10)
$lblTitle.Size = New-Object System.Drawing.Size(510, 28)
$hdr.Controls.Add($lblTitle)

$lblHeaderPlayer = New-Object System.Windows.Forms.Label
$lblHeaderPlayer.Text = "Player: $initName"
$lblHeaderPlayer.Font = $fontBold
$lblHeaderPlayer.ForeColor = [System.Drawing.Color]::FromArgb(255, 240, 250)
$lblHeaderPlayer.TextAlign = [System.Drawing.ContentAlignment]::MiddleRight
$lblHeaderPlayer.Location = New-Object System.Drawing.Point(520, 12)
$lblHeaderPlayer.Size = New-Object System.Drawing.Size(184, 24)
$hdr.Controls.Add($lblHeaderPlayer)

$lblGpu = New-Object System.Windows.Forms.Label
$lblGpu.Text = "GPU: $gpuName ($gpuVendor)" + $(if ($gpuDriver) { "  |  Driver $gpuDriver" } else { '' })
$lblGpu.Font = $fontMain
$lblGpu.ForeColor = [System.Drawing.Color]::FromArgb(255, 226, 244)
$lblGpu.Location = New-Object System.Drawing.Point(18, 40)
$lblGpu.Size = New-Object System.Drawing.Size(684, 20)
$hdr.Controls.Add($lblGpu)

# Status strip directly below header
$lblStatusBar = New-Object System.Windows.Forms.Label
$lblStatusBar.Location = New-Object System.Drawing.Point(16, 73)
$lblStatusBar.Size = New-Object System.Drawing.Size(688, 20)
$lblStatusBar.ForeColor = $colCyan
$lblStatusBar.Font = $fontBold
$form.Controls.Add($lblStatusBar)

function New-Card([int]$x, [int]$y, [int]$w, [int]$h, [string]$title) {
    $p = New-Object System.Windows.Forms.Panel
    $p.Location = New-Object System.Drawing.Point($x, $y)
    $p.Size = New-Object System.Drawing.Size($w, $h)
    $p.BackColor = $colCard
    $form.Controls.Add($p)

    $l = New-Object System.Windows.Forms.Label
    $l.Text = $title
    $l.Font = $fontSec
    $l.ForeColor = $colCyan
    $l.Location = New-Object System.Drawing.Point(12, 8)
    $l.Size = New-Object System.Drawing.Size(($w - 24), 20)
    $p.Controls.Add($l)
    $p
}

function New-StyledBtn([System.Windows.Forms.Control]$parent, [string]$text, [int]$x, [int]$y, [int]$w, [int]$h, $bg, $fg = $null) {
    $b = New-Object System.Windows.Forms.Button
    $b.Text = $text
    $b.Location = New-Object System.Drawing.Point($x, $y)
    $b.Size = New-Object System.Drawing.Size($w, $h)
    $b.FlatStyle = 'Flat'
    $b.FlatAppearance.BorderSize = 0
    $b.BackColor = $bg
    $b.ForeColor = if ($fg) { $fg } else { $colText }
    $b.Cursor = [System.Windows.Forms.Cursors]::Hand
    $parent.Controls.Add($b)
    $b
}

function New-TextInput([System.Windows.Forms.Control]$parent, [int]$x, [int]$y, [int]$w, [string]$val) {
    $tb = New-Object System.Windows.Forms.TextBox
    $tb.Location = New-Object System.Drawing.Point($x, $y)
    $tb.Size = New-Object System.Drawing.Size($w, 24)
    $tb.BackColor = $colInput
    $tb.ForeColor = $colText
    $tb.BorderStyle = 'FixedSingle'
    $tb.Text = $val
    $parent.Controls.Add($tb)
    $tb
}

function New-Drop([System.Windows.Forms.Control]$parent, [int]$x, [int]$y, [int]$w, [string[]]$items, [int]$sel) {
    $cb = New-Object System.Windows.Forms.ComboBox
    $cb.Location = New-Object System.Drawing.Point($x, $y)
    $cb.Size = New-Object System.Drawing.Size($w, 24)
    $cb.DropDownStyle = 'DropDownList'
    $cb.BackColor = $colInput
    $cb.ForeColor = $colText
    $cb.FlatStyle = 'Flat'
    foreach ($it in $items) { [void]$cb.Items.Add($it) }
    $cb.SelectedIndex = [Math]::Max(0, [Math]::Min($sel, $items.Count - 1))
    $parent.Controls.Add($cb)
    $cb
}

function Add-Lbl([System.Windows.Forms.Control]$parent, [string]$text, [int]$x, [int]$y, [int]$w, $color = $null) {
    $l = New-Object System.Windows.Forms.Label
    $l.Text = $text
    $l.Location = New-Object System.Drawing.Point($x, $y)
    $l.Size = New-Object System.Drawing.Size($w, 20)
    $l.ForeColor = if ($color) { $color } else { $colMuted }
    $parent.Controls.Add($l)
    $l
}

# --- CARD 1: Profile Swap & Launch ---
$cPlay = New-Card 16 98 688 118 '1. PROFILE && LAUNCH  (Instant Singleplayer <-> Online Co-op Swap)'

$rbCoop = New-Object System.Windows.Forms.RadioButton
$rbCoop.Text = 'Online Co-op  (Isolated data-coop\ save + Live Name HUD + F5 Co-op Menu)'
$rbCoop.Location = New-Object System.Drawing.Point(16, 32)
$rbCoop.Size = New-Object System.Drawing.Size(470, 22)
$rbCoop.ForeColor = $colText
$rbCoop.Font = $fontBold
$cPlay.Controls.Add($rbCoop)

$rbSp = New-Object System.Windows.Forms.RadioButton
$rbSp.Text = 'Singleplayer  (Main data\ playthrough — co-op mod stays 100% disabled)'
$rbSp.Location = New-Object System.Drawing.Point(16, 56)
$rbSp.Size = New-Object System.Drawing.Size(470, 22)
$rbSp.ForeColor = $colText
$cPlay.Controls.Add($rbSp)

$lastMode = Get-Val $stCfg 'mode' 'coop'
if ($lastMode -eq 'sp') { $rbSp.Checked = $true } else { $rbCoop.Checked = $true }

Add-Lbl $cPlay 'Console:' 16 88 55 | Out-Null
$cbConsole = New-Drop $cPlay 74 85 182 @('Xbox Series X', 'Xbox Series S (Low VRAM)') $(if ((Get-Val $stCfg 'console' 'x') -eq 's') { 1 } else { 0 })

Add-Lbl $cPlay 'FPS Cap:' 270 88 55 | Out-Null
$fpsMap = @('30', '40', '60')
$fpsCur = Get-Val $opt 'frame_rate' '60'
$fpsIdx = [Array]::IndexOf($fpsMap, $fpsCur); if ($fpsIdx -lt 0) { $fpsIdx = 2 }
$cbFps = New-Drop $cPlay 328 85 92 @('30 fps', '40 fps', '60 fps') $fpsIdx

$btnPlay = New-StyledBtn $cPlay 'PLAY GAME' 500 30 172 52 $colGreen ([System.Drawing.Color]::White)
$btnPlay.Font = $fontPlay
# Fail-safe: same profile, co-op mod switched off (for when the mod crashes or breaks the screen).
$btnSafe = New-StyledBtn $cPlay 'SAFE START  (mod off)' 500 86 172 24 ([System.Drawing.Color]::FromArgb(92, 70, 28)) $colAmber
$btnSafe.Font = $fontBold

# --- CARD 2: Player Name & Online Co-op Settings ---
$cCoop = New-Card 16 224 688 150 '2. PLAYER NAME && CO-OP SETTINGS  (Synced Live with mods\coop.ini && In-Game HUD/F5)'

Add-Lbl $cCoop 'Player Name:' 16 36 82 $colText | Out-Null
$tbName = New-TextInput $cCoop 100 33 168 $initName
$tbName.MaxLength = 24
$tbName.Font = $fontBold

$lblNameHint = Add-Lbl $cCoop 'In-game HUD, F5 menu && Host Save ID' 276 36 208 $colMuted
$lblNameHint.Font = $fontSmall

$chkHud = New-Object System.Windows.Forms.CheckBox
$chkHud.Text = 'Name HUD'
$chkHud.Location = New-Object System.Drawing.Point(490, 34)
$chkHud.Size = New-Object System.Drawing.Size(92, 22)
$chkHud.ForeColor = $colText
$chkHud.Checked = ($initHud -in 'on', 'true', '1', 'yes')
$cCoop.Controls.Add($chkHud)

$chkAutoConn = New-Object System.Windows.Forms.CheckBox
$chkAutoConn.Text = 'Auto-Join'
$chkAutoConn.Location = New-Object System.Drawing.Point(586, 34)
$chkAutoConn.Size = New-Object System.Drawing.Size(88, 22)
$chkAutoConn.ForeColor = $colText
$chkAutoConn.Checked = ($initAuto -in 'on', 'true', '1', 'yes')
$cCoop.Controls.Add($chkAutoConn)

Add-Lbl $cCoop 'Role:' 16 67 36 | Out-Null
$cbRole = New-Drop $cCoop 54 64 88 @('Host', 'Join') $(if ($initRole -eq 'join') { 1 } else { 0 })

Add-Lbl $cCoop 'Host IP:Port:' 152 67 78 | Out-Null
$tbHost = New-TextInput $cCoop 232 64 176 (Get-Val $coop 'host' '127.0.0.1:27960')

Add-Lbl $cCoop 'Token:' 418 67 44 | Out-Null
$tbToken = New-TextInput $cCoop 464 64 134 (Get-Val $coop 'token' 'coop-dev-1234')

$chkUpnp = New-Object System.Windows.Forms.CheckBox
$chkUpnp.Text = 'UPnP'
$chkUpnp.Location = New-Object System.Drawing.Point(608, 65)
$chkUpnp.Size = New-Object System.Drawing.Size(66, 22)
$chkUpnp.ForeColor = $colText
$chkUpnp.Checked = ((Get-Val $coop 'upnp' 'on') -in 'on', 'true', '1', 'yes')
$cCoop.Controls.Add($chkUpnp)

$btnSaveCoop  = New-StyledBtn $cCoop 'Save && Apply Live' 16 95 142 26 $colCyan ([System.Drawing.Color]::FromArgb(12, 16, 24))
$btnSaveCoop.Font = $fontBold
$btnCopyInv   = New-StyledBtn $cCoop 'Copy Invite (IP | Token)' 164 95 162 26 $colBtn
$btnPasteInv  = New-StyledBtn $cCoop 'Paste Invite && Join' 332 95 140 26 $colBtn
$btnClone     = New-StyledBtn $cCoop $(if ($initRole -eq 'join') { 'Use Host Save' } else { 'Reset Co-op Save' }) 478 95 118 26 $colBtn
$btnBot       = New-StyledBtn $cCoop 'Solo Bot' 602 95 70 26 $colBtn

$btnFirewall  = New-StyledBtn $cCoop 'Allow Host Firewall (UDP 27960)' 16 124 212 22 $colBtn
$btnUpnpTest  = New-StyledBtn $cCoop 'Test UPnP' 234 124 96 22 $colBtn
$btnLogs      = New-StyledBtn $cCoop 'Open Logs' 336 124 98 22 $colBtn
$btnClean     = New-StyledBtn $cCoop 'Clean Up Folder' 440 124 124 22 $colBtn
$btnPack      = New-StyledBtn $cCoop 'Build Zips' 570 124 102 22 $colBtn

# --- CARD 3: Live In-Game Co-op Companion ---
$cLive = New-Card 16 382 688 108 '3. LIVE MULTIPLAYER COMPANION  (Real-Time Mod Telemetry && Controls)'

$lblLiveConn = Add-Lbl $cLive 'GAME: Not running  —  Launch Online Co-op to see live players, ping, UPnP invite & controls.' 16 32 656 $colMuted
$lblLiveConn.Font = $fontBold
$lblLiveConn.UseMnemonic = $false  # show "&" in the live text as-is

$lblLiveStats = Add-Lbl $cLive 'You: ---   |   Peer: ---' 16 54 656 $colText
$lblLiveStats.Font = $fontSmall

$btnLiveNet   = New-StyledBtn $cLive 'Connect / Host Live' 16 76 146 24 $colBtnLive
$btnLiveTp    = New-StyledBtn $cLive 'Teleport to Peer' 168 76 134 24 $colBtnLive
$btnLiveCash  = New-StyledBtn $cLive 'Send $1,000' 308 76 106 24 $colBtnLive
$btnLiveMenu  = New-StyledBtn $cLive 'Toggle F5 Menu' 420 76 122 24 $colBtnLive
$btnLiveSave  = New-StyledBtn $cLive 'Save P2 on Host' 548 76 124 24 $colBtnLive

foreach ($b in @($btnLiveNet, $btnLiveTp, $btnLiveCash, $btnLiveMenu, $btnLiveSave)) {
    $b.Enabled = $false
}

# --- CARD 4: Auto-Download, Scarlett EXE & Fix Everything ---
$cUpd = New-Card 16 498 688 166 '4. AUTO-INSTALL, SCARLETT EXE && UPDATES  (Auto-Pulls larp + Mod + Verifies game_scarlett_master.exe)'

Add-Lbl $cUpd 'Scarlett EXE:' 16 35 86 $colText | Out-Null
$tbScarlett = New-TextInput $cUpd 106 32 346 ''
$tbScarlett.ReadOnly = $true
$btnFindGame = New-StyledBtn $cUpd 'Auto-Find EXE' 458 31 106 26 $colBtnLive
$btnGameDir  = New-StyledBtn $cUpd 'Browse EXE...' 570 31 102 26 $colBtn

Add-Lbl $cUpd 'larp Channel:' 16 66 86 | Out-Null
$chanKeys = @('auto', 'nvidia', 'amd-official', 'amd-iceboerg')
$chanLabels = @(
    "Auto-Detect GPU ($gpuVendor)",
    'NVIDIA — Official gamingwithhomie/larp',
    'AMD — Official gamingwithhomie/larp (AMD)',
    'AMD — iceboerg00/larp-amd (4.x)'
)
$curChan = Get-Val $srcCfg 'larp_channel' 'auto'
$chanIdx = [Array]::IndexOf($chanKeys, $curChan); if ($chanIdx -lt 0) { $chanIdx = 0 }
$cbChan = New-Drop $cUpd 106 63 346 $chanLabels $chanIdx

$lblScarlettBadge = Add-Lbl $cUpd 'Drag && drop game_scarlett_master.exe here' 458 66 216 $colMuted
$lblScarlettBadge.Font = $fontSmall

Add-Lbl $cUpd 'Drive Mod URL / ID:' 16 97 118 | Out-Null
$tbDrive = New-TextInput $cUpd 136 94 536 (Get-Val $srcCfg 'gdrive_mod_url' 'PASTE_GOOGLE_DRIVE_LINK_OR_FILE_ID_HERE')

$btnFixAll   = New-StyledBtn $cUpd 'FIX && INSTALL EVERYTHING (1-Click)' 16 126 238 30 $colCyan ([System.Drawing.Color]::FromArgb(12, 16, 24))
$btnFixAll.Font = $fontBold
$btnUpdLarp  = New-StyledBtn $cUpd 'Update larp (GitHub)' 262 126 200 30 $colBtn
$btnUpdMod   = New-StyledBtn $cUpd 'Update Mod (Google Drive)' 470 126 202 30 $colBtn

# --- CARD 5: Updates, Debug & Fail-safe ---
$cDbg = New-Card 16 672 688 118 '5. UPDATES, DEBUG && FAIL-SAFE  (GitHub releases, network debug panel, roll back)'

$lblUpd = Add-Lbl $cDbg "Installed: $LAUNCHER_EDITION  |  Updates: not checked yet" 16 33 440 $colText
$lblUpd.Font = $fontBold
$lblUpd.AutoEllipsis = $true
$btnUpdCheck = New-StyledBtn $cDbg 'Check Now' 462 30 100 24 $colBtnLive
$btnUpdNotes = New-StyledBtn $cDbg 'Release Page' 568 30 104 24 $colBtn

$chkUpdAuto = New-Object System.Windows.Forms.CheckBox
$chkUpdAuto.Text = 'Check on start'
$chkUpdAuto.Location = New-Object System.Drawing.Point(16, 60)
$chkUpdAuto.Size = New-Object System.Drawing.Size(116, 22)
$chkUpdAuto.ForeColor = $colText
$chkUpdAuto.Checked = ((Get-Val $updCfg 'auto_check' 'on') -in $onValues)
$cDbg.Controls.Add($chkUpdAuto)

$chkUpdAutoInstall = New-Object System.Windows.Forms.CheckBox
$chkUpdAutoInstall.Text = 'Auto-install'
$chkUpdAutoInstall.Location = New-Object System.Drawing.Point(134, 60)
$chkUpdAutoInstall.Size = New-Object System.Drawing.Size(100, 22)
$chkUpdAutoInstall.ForeColor = $colText
$chkUpdAutoInstall.Checked = ((Get-Val $updCfg 'auto_install' 'off') -in $onValues)
$cDbg.Controls.Add($chkUpdAutoInstall)

$btnUpdInstall  = New-StyledBtn $cDbg 'Install Update' 240 58 130 24 $colCyan ([System.Drawing.Color]::FromArgb(12, 16, 24))
$btnUpdInstall.Font = $fontBold
$btnUpdInstall.Enabled = $false
$btnUpdSkip     = New-StyledBtn $cDbg 'Skip Version' 376 58 100 24 $colBtn
$btnUpdSkip.Enabled = $false
$btnRollback    = New-StyledBtn $cDbg 'Roll Back Last Update' 482 58 190 24 $colBtn

$chkDbgPanel = New-Object System.Windows.Forms.CheckBox
$chkDbgPanel.Text = 'In-game debug panel (F9)'
$chkDbgPanel.Location = New-Object System.Drawing.Point(16, 88)
$chkDbgPanel.Size = New-Object System.Drawing.Size(172, 22)
$chkDbgPanel.ForeColor = $colText
$chkDbgPanel.Checked = ((Get-Val $coop 'debug_overlay' 'off') -in $onValues)
$cDbg.Controls.Add($chkDbgPanel)

$chkDbgLog = New-Object System.Windows.Forms.CheckBox
$chkDbgLog.Text = 'Debug log'
$chkDbgLog.Location = New-Object System.Drawing.Point(190, 88)
$chkDbgLog.Size = New-Object System.Drawing.Size(84, 22)
$chkDbgLog.ForeColor = $colText
$chkDbgLog.Checked = ((Get-Val $coop 'log_level' 'info') -in @('debug', 'trace'))
$cDbg.Controls.Add($chkDbgLog)

$chkHostSync = New-Object System.Windows.Forms.CheckBox
$chkHostSync.Text = 'Join: sync Host story'
$chkHostSync.Location = New-Object System.Drawing.Point(276, 88)
$chkHostSync.Size = New-Object System.Drawing.Size(150, 22)
$chkHostSync.ForeColor = $colText
$chkHostSync.Checked = ((Get-Val $coop 'sync_host_save' 'on') -notin @('off', 'false', '0', 'no'))
$cDbg.Controls.Add($chkHostSync)

$btnResync  = New-StyledBtn $cDbg 'Resync P2' 430 86 92 24 $colBtnLive
$btnResync.Enabled = $false
$btnModLog  = New-StyledBtn $cDbg 'Open coop-mod.log' 528 86 144 24 $colBtn

$tip = New-Object System.Windows.Forms.ToolTip
$tip.SetToolTip($btnSafe, 'Starts the selected profile with the co-op mod switched OFF. Use it if the mod crashes the game or breaks the screen.')
$tip.SetToolTip($btnUpdInstall, 'Backs up your current mod + launcher, then installs the new release. Roll Back restores the backup.')
$tip.SetToolTip($btnRollback, 'Restores the files saved before the last update (also works for Update Mod).')
$tip.SetToolTip($chkUpdAutoInstall, 'Install new releases automatically on start (a backup is still made).')
$tip.SetToolTip($chkDbgPanel, 'Live ping, jitter, playback delay, guessed-ahead %, packets and Player 2 distance under the HUD badge. F9 toggles it in-game.')
$tip.SetToolTip($chkDbgLog, 'Writes extra detail to logs\coop-mod.log (use when reporting a problem).')
$tip.SetToolTip($chkHostSync, 'When joining, download the Host''s current story save before the game starts.')
$tip.SetToolTip($btnResync, 'Fail-safe: clears Player 2''s buffered movement when they are stuck or rubber-banding.')

# --- Live Activity Log Box ---
$tbLog = New-Object System.Windows.Forms.TextBox
$tbLog.Location = New-Object System.Drawing.Point(16, 798)
$tbLog.Size = New-Object System.Drawing.Size(688, 106)
$tbLog.Multiline = $true
$tbLog.ReadOnly = $true
$tbLog.ScrollBars = 'Vertical'
$tbLog.BackColor = $colInput
$tbLog.ForeColor = [System.Drawing.Color]::FromArgb(186, 224, 212)
$tbLog.Font = $fontMono
$tbLog.BorderStyle = 'FixedSingle'
$form.Controls.Add($tbLog)

# --- Live IPC State ---
$script:liveStatus = $null
$script:lastLoggedPeer = ''
$script:lastLoggedToast = ''

function Log-Msg([string]$msg) {
    $ts = (Get-Date).ToString('HH:mm:ss')
    $tbLog.AppendText("[$ts] $msg`r`n")
    $tbLog.SelectionStart = $tbLog.TextLength
    $tbLog.ScrollToCaret()
    [System.Windows.Forms.Application]::DoEvents()
}

function Send-ModCommand([string]$Command) {
    try {
        Add-Content -LiteralPath $cmdFile -Value $Command -Encoding ASCII
        $true
    } catch {
        Log-Msg "Failed to send live command '$Command': $($_.Exception.Message)"
        $false
    }
}

function Get-LiveModStatus {
    if (-not (Test-Path -LiteralPath $statusJson)) { return $null }
    try {
        $raw = Get-Content -LiteralPath $statusJson -Raw -ErrorAction Stop
        if (-not $raw) { return $null }
        $obj = $raw | ConvertFrom-Json -ErrorAction Stop
        if (-not $obj.running) { return $null }
        $procId = [int]$obj.pid
        if ($procId -le 0) { return $null }
        $proc = Get-Process -Id $procId -ErrorAction SilentlyContinue
        if (-not $proc) { return $null }
        return $obj
    } catch {
        return $null
    }
}

function Refresh-LivePanel {
    if (Test-Path -LiteralPath $launchErrFile) {
        try {
            $errLines = Get-Content -LiteralPath $launchErrFile -ErrorAction SilentlyContinue
            Remove-Item -LiteralPath $launchErrFile -Force -ErrorAction SilentlyContinue
            if ($errLines) {
                Log-Msg '=== LAST LAUNCH ERROR ==='
                foreach ($el in $errLines) { Log-Msg "  $el" }
            }
        } catch {}
    }

    $st = Get-LiveModStatus
    $script:liveStatus = $st

    if ($null -eq $st) {
        $lblLiveConn.Text = 'GAME: Not running  —  Launch Online Co-op to see live players, ping, UPnP invite & controls.'
        $lblLiveConn.ForeColor = $colMuted
        $lblLiveStats.Text = "Configured: $(Sanitize-PlayerName $tbName.Text $defaultUser)  |  Mode: $(if ($cbRole.SelectedIndex -eq 1) { 'Join' } else { 'Host' })  |  HUD Badge: $(if ($chkHud.Checked) { 'ON' } else { 'OFF' })"
        $btnLiveNet.Text = 'Connect / Host Live'
        $btnLiveTp.Text = 'Teleport to Peer'
        foreach ($b in @($btnLiveNet, $btnLiveTp, $btnLiveCash, $btnLiveMenu, $btnLiveSave, $btnResync)) {
            $b.Enabled = $false
        }
        $script:lastLoggedPeer = ''
        return
    }

    $btnLiveNet.Enabled = $true
    $btnLiveMenu.Enabled = $true
    $btnResync.Enabled = [bool]$st.peer_connected
    # F9 in-game flips debug_overlay; mirror it here without writing it back.
    if ($null -ne $st.debug_overlay -and [bool]$st.debug_overlay -ne $chkDbgPanel.Checked) {
        $script:suppressDbgEvents = $true
        $chkDbgPanel.Checked = [bool]$st.debug_overlay
        $script:suppressDbgEvents = $false
    }
    $btnLiveNet.Text = if ($st.net_active) { 'Disconnect Live' } elseif ($st.role -eq 'host') { 'Start Hosting Live' } else { 'Connect Live' }

    if ($st.peer_connected) {
        $rttTxt = if ($null -ne $st.rtt_ms) { "$($st.rtt_ms) ms" } else { '...' }
        $spawnTxt = if ($st.p2_ped_spawned) { 'In-World' } else { 'Spawning' }
        $netTxt = if ($st.net) { "  |  jitter $($st.net.jitter_ms) ms, delay $($st.net.delay_ms) ms, guessed $($st.net.ext_pct)%" } else { '' }
        $lblLiveConn.Text = "LIVE  |  $($st.player_name) <-> $($st.peer_name) ($rttTxt)  |  P2: $spawnTxt$netTxt"
        $lblLiveConn.ForeColor = [System.Drawing.Color]::FromArgb(88, 236, 152)
        $btnLiveTp.Enabled = $true
        $btnLiveTp.Text = "TP to $($st.peer_name)"
        $btnLiveCash.Enabled = $true
        $btnLiveSave.Enabled = ($st.role -eq 'host')
        if ($script:lastLoggedPeer -ne $st.peer_name) {
            $script:lastLoggedPeer = $st.peer_name
            Log-Msg "[LIVE] Connected with $($st.peer_name) (RTT $rttTxt)!"
        }
    } elseif ($st.net_active) {
        $extra = if ($st.role -eq 'host') {
            if ($st.upnp_external) { "UPnP: $($st.upnp_external)" } else { "UDP $($st.listen_port)" }
        } else {
            "Target: $($st.host_addr)"
        }
        $lblLiveConn.Text = "IN-GAME ($($st.role.ToUpperInvariant()))  |  You: $($st.player_name)  |  $extra  |  Waiting..."
        $lblLiveConn.ForeColor = $colAmber
        $btnLiveTp.Enabled = $false
        $btnLiveTp.Text = 'Teleport to Peer'
        $btnLiveCash.Enabled = $false
        $btnLiveSave.Enabled = $false
        $script:lastLoggedPeer = ''
    } else {
        $lblLiveConn.Text = "IN-GAME (OFFLINE)  |  You: $($st.player_name)  |  Click 'Connect / Host Live' or press F5"
        $lblLiveConn.ForeColor = $colRed
        $btnLiveTp.Enabled = $false
        $btnLiveCash.Enabled = $false
        $btnLiveSave.Enabled = $false
        $script:lastLoggedPeer = ''
    }

    $p1Str = "$($st.player_name): $($st.p1_char) (`$$($st.p1_wallet)/B:`$$($st.p1_bank)) Car:$($st.p1_car)"
    $p2Str = if ($st.peer_connected) {
        $sv = if ($st.p2_saved_on_host) { ' [Saved]' } else { '' }
        "$($st.peer_name): $($st.p2_char) (`$$($st.p2_wallet)/B:`$$($st.p2_bank))$sv"
    } else {
        'Peer: offline'
    }
    $lblLiveStats.Text = "$p1Str   ||   $p2Str"

    if ($st.toast -and $st.toast -ne $script:lastLoggedToast) {
        $script:lastLoggedToast = $st.toast
        Log-Msg "[MOD] $($st.toast)"
    }
}

function Refresh-Status {
    $hasLarp = Test-Path -LiteralPath (Join-Path $binDir 'larp.exe')
    $hasDll  = Test-Path -LiteralPath (Join-Path $modsDir 'coop_mod.dll')
    $hasGame = $false
    $scarlettExePath = ''
    if (Test-Path -LiteralPath $gameDirFile) {
        $gd = (Get-Content -LiteralPath $gameDirFile -TotalCount 1).Trim()
        if ($gd) {
            $cand = Join-Path $gd 'game_scarlett_master.exe'
            if (Test-Path -LiteralPath $cand) {
                $hasGame = $true
                $scarlettExePath = $cand
            }
        }
    }
    $hasCoopSave = Test-Path -LiteralPath (Join-Multi @($Root, 'data-coop', '7952987A', 'saves'))
    $sLarp = if ($hasLarp) { 'larp.exe: OK' } else { 'larp.exe: AUTO-INSTALL' }
    $sMod  = if ($hasDll)  { 'coop_mod.dll: OK' } else { 'coop_mod.dll: AUTO-INSTALL' }
    $sGame = if ($hasGame) { 'Scarlett EXE: OK' } else { 'Scarlett EXE: NOT SET' }
    $sSave = if ($hasCoopSave) { 'Co-op Save: OK' } else { 'Co-op Save: auto-clone' }
    $lblStatusBar.Text = "$sLarp   |   $sMod   |   $sGame   |   $sSave"
    $lblHeaderPlayer.Text = "Player: $(Sanitize-PlayerName $tbName.Text $defaultUser)"
    if ($hasGame) {
        $tbScarlett.Text = $scarlettExePath
    } else {
        $tbScarlett.Text = '(Not set — click Auto-Find EXE or Browse EXE)'
    }
}

function Save-AllSettings([switch]$SyncLive) {
    $roleVal  = if ($cbRole.SelectedIndex -eq 1) { 'join' } else { 'host' }
    $upnpVal  = if ($chkUpnp.Checked) { 'on' } else { 'off' }
    $hudVal   = if ($chkHud.Checked) { 'on' } else { 'off' }
    $autoVal  = if ($chkAutoConn.Checked) { 'on' } else { 'off' }
    $dbgVal   = if ($chkDbgPanel.Checked) { 'on' } else { 'off' }
    $syncVal  = if ($chkHostSync.Checked) { 'on' } else { 'off' }
    $levelVal = if ($chkDbgLog.Checked) { 'debug' } else { 'info' }
    $fpsVal   = $fpsMap[$cbFps.SelectedIndex]
    $conVal   = if ($cbConsole.SelectedIndex -eq 1) { 's' } else { 'x' }
    $modeVal  = if ($rbSp.Checked) { 'sp' } else { 'coop' }
    $chanVal  = $chanKeys[$cbChan.SelectedIndex]
    $cleanName = Sanitize-PlayerName $tbName.Text $(if ($roleVal -eq 'join') { $defaultUser } else { 'Host' })
    $tbName.Text = $cleanName
    $lblHeaderPlayer.Text = "Player: $cleanName"

    # options.ini (create neutral defaults if missing; preserve wave_lanes/heap_first_lane if present)
    if (-not (Test-Path -LiteralPath $optionsIni)) {
        $defOpt = @(
            "frame_rate = $fpsVal",
            'stream_budget = default',
            'wave_lanes = default',
            'darner_mouse = off',
            'fsr_fg_version = default',
            'gpu_debug = off',
            'heap_first_lane = default'
        )
        Set-Content -LiteralPath $optionsIni -Value $defOpt -Encoding ASCII
    } else {
        Write-KeyValuesPreserving $optionsIni @{ frame_rate = $fpsVal }
    }

    # mods\coop.ini
    $coopBody = @"
; larp 2-Player Free-Roam Co-op configuration
; Press F5 in-game to open the Co-op Menu.

[coop]
role = $roleVal
host = $($tbHost.Text.Trim())
listen_port = 27960
token = $($tbToken.Text.Trim())
upnp = $upnpVal
auto_connect = $autoVal
show_hud_badge = $hudVal
debug_overlay = $dbgVal
sync_host_save = $syncVal
player_name = $cleanName
log_level = $levelVal
"@
    Set-Content -LiteralPath $coopIni -Value $coopBody -Encoding ASCII
    Save-UpdatePrefs

    # mod-source.ini
    $srcBody = @"
; Auto-download sources for Play-GTA6.cmd
[sources]
larp_channel = $chanVal
gdrive_mod_url = $($tbDrive.Text.Trim())
"@
    Set-Content -LiteralPath $sourceIni -Value $srcBody -Encoding ASCII

    # launcher-state.ini
    Set-Content -LiteralPath $stateIni -Value @("mode = $modeVal", "console = $conVal") -Encoding ASCII

    if ($SyncLive -and (Get-LiveModStatus)) {
        if (Send-ModCommand 'reload_config') {
            Log-Msg "Pushed settings live to running GTA VI (Player Name='$cleanName', Role=$roleVal, HUD=$hudVal)!"
        }
    }
}

function Set-ScarlettExePath([string]$PathOrDir, [switch]$VerifyHash) {
    if (-not $PathOrDir) { return $false }
    $p = $PathOrDir.Trim().Trim('"')
    $gameDir = $null
    $exePath = $null
    if (Test-Path -LiteralPath $p -PathType Leaf) {
        if ([System.IO.Path]::GetFileName($p) -ieq 'game_scarlett_master.exe') {
            $exePath = $p
            $gameDir = Split-Path -Parent $p
        } else {
            return $false
        }
    } elseif (Test-Path -LiteralPath $p -PathType Container) {
        $cand = Join-Path $p 'game_scarlett_master.exe'
        if (Test-Path -LiteralPath $cand -PathType Leaf) {
            $exePath = $cand
            $gameDir = $p
        } else {
            return $false
        }
    } else {
        return $false
    }

    [System.IO.File]::WriteAllText($gameDirFile, $gameDir, [System.Text.UTF8Encoding]::new($false))
    $tbScarlett.Text = $exePath
    Log-Msg "Linked Scarlett EXE: $exePath"
    if ($VerifyHash) {
        $lblScarlettBadge.Text = 'Verifying v1.0.2.1 SHA-256...'
        $lblScarlettBadge.ForeColor = $colAmber
        [System.Windows.Forms.Application]::DoEvents()
        $hash = (Get-FileHash -LiteralPath $exePath -Algorithm SHA256).Hash
        if ($hash -eq $EXPECTED_SHA256) {
            $lblScarlettBadge.Text = 'VERIFIED: Xbox Series v1.0.2.1'
            $lblScarlettBadge.ForeColor = [System.Drawing.Color]::FromArgb(88, 236, 152)
            Log-Msg "Scarlett EXE VERIFIED: Xbox Series master v1.0.2.1 ($($hash.Substring(0,16)))"
        } else {
            $lblScarlettBadge.Text = 'HASH MISMATCH (need v1.0.2.1!)'
            $lblScarlettBadge.ForeColor = $colRed
            Log-Msg "WARNING: game_scarlett_master.exe SHA-256 MISMATCH!"
            Log-Msg "  Found:    $hash"
            Log-Msg "  Expected: $EXPECTED_SHA256 (GTA VI Xbox Series v1.0.2.1)"
            Log-Msg '  larp.exe & coop_mod.dll require the exact unmodified v1.0.2.1 build!'
        }
    } else {
        $lblScarlettBadge.Text = 'Scarlett EXE linked (ready for larp)'
        $lblScarlettBadge.ForeColor = $colCyan
    }
    Refresh-Status
    $true
}

function Find-ScarlettExeAuto {
    Log-Msg 'Scanning drives & common folders for game_scarlett_master.exe...'
    $skipNames = @('Windows', 'ProgramData', '$Recycle.Bin', 'System Volume Information', 'Recovery', 'PerfLogs', 'MSOCache', 'Intel', 'AMD', 'NVIDIA', 'AppData', 'node_modules', '.git', 'cache')
    $candidates = [System.Collections.Generic.List[string]]::new()

    # Check direct high-probability spots first (instant!)
    $quickRoots = [System.Collections.Generic.List[string]]::new()
    $quickRoots.Add($Root)
    $parentDir = Split-Path -Parent $Root
    if ($parentDir) { $quickRoots.Add($parentDir) }
    $quickRoots.Add([Environment]::GetFolderPath('Desktop'))
    $quickRoots.Add((Join-Path $env:USERPROFILE 'Downloads'))
    foreach ($drv in [System.IO.DriveInfo]::GetDrives()) {
        if ($drv.IsReady -and ($drv.DriveType -in @([System.IO.DriveType]::Fixed, [System.IO.DriveType]::Removable))) {
            $quickRoots.Add($drv.RootDirectory.FullName)
        }
    }

    $visited = @{}
    foreach ($base in $quickRoots) {
        if (-not $base -or -not (Test-Path -LiteralPath $base)) { continue }
        $norm = $base.TrimEnd('\')
        if ($visited.ContainsKey($norm.ToLowerInvariant())) { continue }
        $visited[$norm.ToLowerInvariant()] = $true

        $direct = Join-Path $base 'game_scarlett_master.exe'
        if (Test-Path -LiteralPath $direct -PathType Leaf) {
            $candidates.Add($direct)
            break
        }
        # Depth 1 & Depth 2 search (catches C:\GTA6...\, D:\Games\GTA6...\, C:\Users\...\Desktop\GTA6...\)
        try {
            $d1 = [System.IO.Directory]::GetDirectories($base)
            foreach ($dir1 in $d1) {
                $n1 = [System.IO.Path]::GetFileName($dir1)
                if ($skipNames -contains $n1) { continue }
                $c1 = Join-Path $dir1 'game_scarlett_master.exe'
                if (Test-Path -LiteralPath $c1 -PathType Leaf) {
                    $candidates.Add($c1)
                    break
                }
                if ($n1 -match 'GTA|Game|Xbox|Scarlett|Cyber|Play|Desktop|Download|Program|Steam|larp') {
                    try {
                        foreach ($dir2 in [System.IO.Directory]::GetDirectories($dir1)) {
                            $c2 = Join-Path $dir2 'game_scarlett_master.exe'
                            if (Test-Path -LiteralPath $c2 -PathType Leaf) {
                                $candidates.Add($c2)
                                break
                            }
                        }
                    } catch {}
                }
                if ($candidates.Count -gt 0) { break }
            }
        } catch {}
        if ($candidates.Count -gt 0) { break }
    }

    if ($candidates.Count -gt 0) {
        $found = $candidates[0]
        Log-Msg "AUTO-FOUND Scarlett EXE: $found"
        return (Set-ScarlettExePath $found -VerifyHash)
    }
    Log-Msg '[INFO] Could not auto-locate game_scarlett_master.exe — click "Browse EXE..." or drag & drop it onto the launcher.'
    $false
}

function Prompt-GameDir {
    $dlg = New-Object System.Windows.Forms.OpenFileDialog
    $dlg.Title = 'Select game_scarlett_master.exe (GTA VI Xbox Series v1.0.2.1)'
    $dlg.Filter = 'GTA VI Scarlett Executable (game_scarlett_master.exe)|game_scarlett_master.exe|All Executables (*.exe)|*.exe'
    $dlg.FileName = 'game_scarlett_master.exe'
    if (Test-Path -LiteralPath $gameDirFile) {
        $curDir = (Get-Content -LiteralPath $gameDirFile -TotalCount 1).Trim()
        if ($curDir -and (Test-Path -LiteralPath $curDir)) { $dlg.InitialDirectory = $curDir }
    }
    if ($dlg.ShowDialog() -ne [System.Windows.Forms.DialogResult]::OK) { return $false }
    $chosen = $dlg.FileName
    if (-not (Set-ScarlettExePath $chosen -VerifyHash)) {
        Log-Msg "ERROR: Please pick game_scarlett_master.exe (got: $chosen)"
        [System.Windows.Forms.MessageBox]::Show("Please select game_scarlett_master.exe.`r`nSelected: $chosen", 'GTA VI Launcher') | Out-Null
        return $false
    }
    $true
}

function Install-LarpFromGitHub([switch]$ForceFull) {
    Save-AllSettings
    $chan = $chanKeys[$cbChan.SelectedIndex]
    if ($chan -eq 'auto') {
        $chan = if ($isAmd) { 'amd-official' } else { 'nvidia' }
    }
    $hasFullRuntime = (Test-Path -LiteralPath (Join-Path $binDir 'larp.exe')) -and (Test-Path -LiteralPath (Join-Path $binDir 'SDL3.dll'))
    $hasExisting = $hasFullRuntime -and (-not $ForceFull)
    Log-Msg "Fetching latest larp release from GitHub (channel=$chan, mode=$(if ($hasExisting) { 'UPDATE' } else { 'FULL' }))..."

    $headers = @{ 'User-Agent' = 'larp-coop-launcher/3.1'; 'Accept' = 'application/vnd.github+json' }
    $asset = $null
    $tagName = ''

    if ($chan -eq 'amd-iceboerg') {
        $rels = Invoke-RestMethod -Uri 'https://api.github.com/repos/iceboerg00/larp-amd/releases?per_page=10' -Headers $headers
        foreach ($r in $rels) {
            if ($r.draft) { continue }
            $a = $r.assets | Where-Object { $_.name -match '\.zip$' } | Select-Object -First 1
            if ($a) { $asset = $a; $tagName = $r.tag_name; break }
        }
    } else {
        $rels = Invoke-RestMethod -Uri 'https://api.github.com/repos/gamingwithhomie/larp/releases?per_page=15' -Headers $headers
        $gpuPat = if ($chan -eq 'amd-official') { 'windows-amd' } else { 'windows-nvidia' }
        $kindPat = if ($hasExisting) { 'UPDATE\.zip$' } else { 'FULL\.zip$' }
        foreach ($r in $rels) {
            if ($r.draft) { continue }
            $a = $r.assets | Where-Object { $_.name -match $gpuPat -and $_.name -match $kindPat } | Select-Object -First 1
            if (-not $a) {
                $a = $r.assets | Where-Object { $_.name -match $gpuPat -and $_.name -match 'FULL\.zip$' } | Select-Object -First 1
            }
            if ($a) { $asset = $a; $tagName = $r.tag_name; break }
        }
    }

    if (-not $asset) {
        throw "Could not find a matching Windows zip asset on GitHub for channel '$chan'."
    }

    $sizeMb = [Math]::Round($asset.size / 1MB, 1)
    Log-Msg "Found release $tagName -> $($asset.name) ($sizeMb MB). Downloading..."
    $tmp = Join-Path $env:TEMP ('larp-gh-' + [guid]::NewGuid().ToString('n'))
    $zipFile = Join-Path $tmp $asset.name
    $extDir  = Join-Path $tmp 'extract'
    New-Item -ItemType Directory -Force $tmp, $extDir | Out-Null

    try {
        Invoke-WebRequest -Uri $asset.browser_download_url -OutFile $zipFile -Headers $headers -UseBasicParsing
        Log-Msg 'Extracting official larp files (preserving saves, cache, options.ini, mods)...'
        Expand-Archive -LiteralPath $zipFile -DestinationPath $extDir -Force

        $larpExeFound = Get-ChildItem -LiteralPath $extDir -Recurse -Filter 'larp.exe' | Select-Object -First 1
        if (-not $larpExeFound) { throw 'Downloaded zip did not contain larp.exe!' }

        $srcBinDir = $larpExeFound.Directory.FullName
        $srcRoot   = if ($larpExeFound.Directory.Name -ieq 'bin') { $larpExeFound.Directory.Parent.FullName } else { $srcBinDir }

        if ($srcBinDir -ne $srcRoot) {
            $srcShaderRep = Join-Path $srcBinDir 'shader-replace'
            $dstShaderRep = Join-Path $binDir 'shader-replace'
            if ((Test-Path -LiteralPath $srcShaderRep) -and (Test-Path -LiteralPath $dstShaderRep)) {
                Remove-Item -LiteralPath $dstShaderRep -Recurse -Force -ErrorAction SilentlyContinue
            }
            Copy-Item -Path (Join-Path $srcBinDir '*') -Destination $binDir -Recurse -Force
        } else {
            Copy-Item -LiteralPath $larpExeFound.FullName -Destination (Join-Path $binDir 'larp.exe') -Force
        }

        foreach ($meta in @('BUILD.txt', 'README.txt')) {
            $mSrc = Join-Path $srcRoot $meta
            if (Test-Path -LiteralPath $mSrc) {
                Copy-Item -LiteralPath $mSrc -Destination (Join-Path $Root $meta) -Force
            }
        }
        Log-Msg "SUCCESS: Updated larp to $tagName ($($asset.name))!"
    } finally {
        Remove-Item -LiteralPath $tmp -Recurse -Force -ErrorAction SilentlyContinue
    }
    Refresh-Status
}

function Download-DriveZip([string]$FileId, [string]$OutFile) {
    $candidates = @(
        "https://drive.usercontent.google.com/download?id=$FileId&export=download&confirm=t",
        "https://drive.google.com/uc?export=download&confirm=t&id=$FileId"
    )
    $headers = @{ 'User-Agent' = 'larp-coop-launcher/3.1' }
    foreach ($u in $candidates) {
        try {
            $sess = New-Object Microsoft.PowerShell.Commands.WebRequestSession
            Invoke-WebRequest -Uri $u -OutFile $OutFile -Headers $headers -WebSession $sess -UseBasicParsing -MaximumRedirection 10
            $bytes = [System.IO.File]::ReadAllBytes($OutFile)
            if ($bytes.Length -ge 64 -and $bytes[0] -eq 0x50 -and $bytes[1] -eq 0x4B) {
                return $bytes.Length
            }
            # Handle Google Drive HTML interstitial confirmation form if returned
            $html = [System.Text.Encoding]::UTF8.GetString($bytes)
            if ($html -match 'name="confirm"\s+value="([^"]+)"' -and $html -match 'name="uuid"\s+value="([^"]+)"') {
                $confUrl = "https://drive.usercontent.google.com/download?id=$FileId&export=download&confirm=$($Matches[1])&uuid=$($Matches[2])"
                Invoke-WebRequest -Uri $confUrl -OutFile $OutFile -Headers $headers -WebSession $sess -UseBasicParsing -MaximumRedirection 10
                $bytes2 = [System.IO.File]::ReadAllBytes($OutFile)
                if ($bytes2.Length -ge 64 -and $bytes2[0] -eq 0x50 -and $bytes2[1] -eq 0x4B) {
                    return $bytes2.Length
                }
            }
        } catch {
            # Try next candidate
        }
    }
    throw 'Google Drive did not return a valid ZIP file. Verify internet access and that the file is shared as "Anyone with the link -> Viewer"!'
}

# --- Mod pack install (shared by the Google Drive update and the GitHub release update) ---
# Copies the files from an extracted pack into place. Returns $true if bin\gta6-launcher.ps1 changed.
function Install-ModPackFiles([string]$extDir, [switch]$ApplyHostSaveToCoop) {
    # Always update mods\coop_mod.dll; keep user's mods\coop.ini if it already exists
    $dllFound = Get-ChildItem -LiteralPath $extDir -Recurse -Filter 'coop_mod.dll' | Select-Object -First 1
    if ($dllFound) {
        Copy-Item -LiteralPath $dllFound.FullName -Destination (Join-Path $modsDir 'coop_mod.dll') -Force
        Log-Msg '  Installed mods\coop_mod.dll'
    }
    $iniFound = Get-ChildItem -LiteralPath $extDir -Recurse -Filter 'coop.ini' | Select-Object -First 1
    if ($iniFound -and -not (Test-Path -LiteralPath $coopIni)) {
        Copy-Item -LiteralPath $iniFound.FullName -Destination $coopIni -Force
    }

    # Install coop-bot.exe into tools\
    $botFound = Get-ChildItem -LiteralPath $extDir -Recurse -Filter 'coop-bot.exe' | Select-Object -First 1
    if ($botFound) {
        New-Item -ItemType Directory -Force $toolsDir | Out-Null
        Copy-Item -LiteralPath $botFound.FullName -Destination (Join-Path $toolsDir 'coop-bot.exe') -Force
        Log-Msg '  Installed tools\coop-bot.exe'
    }

    # Install updated co-op scripts & launcher self-update into bin\
    $launcherUpdated = $false
    foreach ($psName in @('launch-coop.ps1', 'clone-save.ps1', 'cleanup-larp-folder.ps1', 'build-release-packs.ps1', 'gta6-launcher.ps1')) {
        $f = Get-ChildItem -LiteralPath $extDir -Recurse -Filter $psName | Select-Object -First 1
        if ($f) {
            $dst = Join-Path $binDir $psName
            if ($psName -eq 'gta6-launcher.ps1' -and (Test-Path -LiteralPath $dst)) {
                $hOld = (Get-FileHash -LiteralPath $dst -Algorithm SHA256).Hash
                $hNew = (Get-FileHash -LiteralPath $f.FullName -Algorithm SHA256).Hash
                if ($hOld -ne $hNew) { $launcherUpdated = $true }
            }
            Copy-Item -LiteralPath $f.FullName -Destination $dst -Force
            Log-Msg "  Updated bin\$psName"
        }
    }
    $cmdFound = Get-ChildItem -LiteralPath $extDir -Recurse -Filter 'Play-GTA6.cmd' | Select-Object -First 1
    if ($cmdFound) {
        Copy-Item -LiteralPath $cmdFound.FullName -Destination (Join-Path $Root 'Play-GTA6.cmd') -Force
    }
    # Install bundled Host Story Save (tools\host-save\7952987A\saves\) so Joiners share Host's story progression!
    $hostSaveExtracted = Join-Multi @($extDir, 'host-save', '7952987A', 'saves')
    if (Test-Path -LiteralPath $hostSaveExtracted) {
        $toolsHostSave = Join-Multi @($toolsDir, 'host-save', '7952987A', 'saves')
        New-Item -ItemType Directory -Force $toolsHostSave | Out-Null
        Copy-Item -Path (Join-Path $hostSaveExtracted '*') -Destination $toolsHostSave -Recurse -Force
        Log-Msg '  Installed bundled Host Story Save (tools\host-save\)'

        $coopSavesDst = Join-Multi @($Root, 'data-coop', '7952987A', 'saves')
        $isJoinRole = ($cbRole.SelectedIndex -eq 1)
        # Seed an empty co-op profile; only overwrite a Joiner's saves when asked (Drive update).
        if (-not (Test-Path -LiteralPath $coopSavesDst) -or ($ApplyHostSaveToCoop -and $isJoinRole)) {
            New-Item -ItemType Directory -Force $coopSavesDst | Out-Null
            Copy-Item -Path (Join-Path $toolsHostSave '*') -Destination $coopSavesDst -Recurse -Force
            Log-Msg '  Applied Host Story Save to data-coop\ (Lucia & Host story unlocks ready!)'
        }
    }
    $launcherUpdated
}

# --- Backups & roll back (fail-safe for updates) ---
$installTracked = @(
    'mods\coop_mod.dll', 'mods\coop.ini', 'tools\coop-bot.exe',
    'bin\gta6-launcher.ps1', 'bin\launch-coop.ps1', 'bin\clone-save.ps1',
    'bin\cleanup-larp-folder.ps1', 'bin\build-release-packs.ps1', 'bin\.launcher-embedded-stamp',
    'Play-GTA6.cmd', 'launcher-updates.ini'
)

function Get-InstalledEdition {
    # The newer of: the release last installed by the updater, and this launcher's own edition
    # (a launcher put in by hand must not offer its own release again as an update).
    $fromIni = Get-Val (Read-SimpleIni $updatesIni) 'installed' ''
    if (-not $fromIni) { return $LAUNCHER_EDITION }
    $vIni = ConvertTo-ReleaseVersion $fromIni
    $vOwn = ConvertTo-ReleaseVersion $LAUNCHER_EDITION
    if ($vIni -and $vOwn -and $vOwn -gt $vIni) { return $LAUNCHER_EDITION }
    $fromIni
}

function Set-UpdateKeys([hashtable]$Values) {
    Write-KeyValuesPreserving $updatesIni $Values
    $script:updCfg = Read-SimpleIni $updatesIni
}

function Save-UpdatePrefs {
    Set-UpdateKeys @{
        auto_check   = $(if ($chkUpdAuto.Checked) { 'on' } else { 'off' })
        auto_install = $(if ($chkUpdAutoInstall.Checked) { 'on' } else { 'off' })
    }
}

function New-InstallBackup([string]$Reason) {
    $stamp = Get-Date -Format 'yyyyMMdd-HHmmss-fff'
    $dir = Join-Path $backupsDir "before-$Reason-$stamp"
    New-Item -ItemType Directory -Force $dir | Out-Null
    $files = @($installTracked | Where-Object { Test-Path -LiteralPath (Join-Path $Root $_) })
    foreach ($rel in $files) {
        $dst = Join-Path $dir $rel
        New-Item -ItemType Directory -Force (Split-Path -Parent $dst) | Out-Null
        Copy-Item -LiteralPath (Join-Path $Root $rel) -Destination $dst -Force
    }
    $exeNote = ''
    if ($launcherExe -and (Test-Path -LiteralPath $launcherExe)) {
        Copy-Item -LiteralPath $launcherExe -Destination (Join-Path $dir 'launcher.exe') -Force
        $exeNote = $launcherExe
    }
    Set-Content -LiteralPath (Join-Path $dir 'backup.ini') -Encoding ASCII -Value @(
        "reason = $Reason", "created = $(Get-Date -Format s)",
        "edition = $(Get-InstalledEdition)", "launcher_exe = $exeNote")
    Set-Content -LiteralPath (Join-Path $dir 'files.txt') -Value $files -Encoding ASCII
    # RESTORE.cmd still works if a newer launcher no longer has the Roll Back button.
    $cmd = @('@echo off', 'rem Puts back the co-op files saved in this folder. Close the game first.', 'cd /d "%~dp0"')
    foreach ($rel in $files) { $cmd += "copy /y `"$rel`" `"..\..\$rel`" >nul" }
    if ($exeNote) { $cmd += "copy /y `"launcher.exe`" `"$exeNote`" >nul" }
    $cmd += @('echo Restored. Start the launcher again.', 'pause')
    Set-Content -LiteralPath (Join-Path $dir 'RESTORE.cmd') -Value $cmd -Encoding ASCII

    # Keep the 6 newest backups made by the launcher.
    Get-ChildItem -LiteralPath $backupsDir -Directory -Filter 'before-*' |
        Sort-Object CreationTime -Descending | Select-Object -Skip 6 |
        ForEach-Object { Remove-Item -LiteralPath $_.FullName -Recurse -Force -ErrorAction SilentlyContinue }

    Log-Msg "Backup saved: backups\$(Split-Path -Leaf $dir)  ($($files.Count) files)"
    $dir
}

function Restore-LastBackup {
    if (Get-Process -Name 'larp' -ErrorAction SilentlyContinue) {
        throw 'Close GTA VI (larp.exe) first before rolling back.'
    }
    $latest = $null
    if (Test-Path -LiteralPath $backupsDir) {
        $latest = Get-ChildItem -LiteralPath $backupsDir -Directory -Filter 'before-*' |
            Where-Object { $_.Name -notlike 'before-rollback-*' -and (Test-Path -LiteralPath (Join-Path $_.FullName 'files.txt')) } |
            Sort-Object CreationTime -Descending | Select-Object -First 1
    }
    if (-not $latest) {
        Log-Msg 'No update backup found yet (one is made before every update).'
        return
    }
    $info = Read-SimpleIni (Join-Path $latest.FullName 'backup.ini')
    $ans = [System.Windows.Forms.MessageBox]::Show(
        "Restore the co-op files saved before '$($info['reason'])' on $($info['created'])?`r`n(Version then: $($info['edition']))`r`n`r`nYour current files are backed up first. Saves are not touched.",
        'Roll Back',
        [System.Windows.Forms.MessageBoxButtons]::YesNo)
    if ($ans -ne [System.Windows.Forms.DialogResult]::Yes) { return }

    $null = New-InstallBackup 'rollback'
    $files = Get-Content -LiteralPath (Join-Path $latest.FullName 'files.txt')
    foreach ($rel in $files) {
        if (-not $rel) { continue }
        $dst = Join-Path $Root $rel
        New-Item -ItemType Directory -Force (Split-Path -Parent $dst) | Out-Null
        Copy-Item -LiteralPath (Join-Path $latest.FullName $rel) -Destination $dst -Force
    }
    $savedExe = Join-Path $latest.FullName 'launcher.exe'
    if ($info['launcher_exe'] -and (Test-Path -LiteralPath $savedExe)) {
        Copy-Item -LiteralPath $savedExe -Destination $info['launcher_exe'] -Force
    }
    $script:updCfg = Read-SimpleIni $updatesIni
    Log-Msg "Rolled back to the files from $($latest.Name)."
    [System.Windows.Forms.MessageBox]::Show('Roll back done. Close and reopen the launcher.', 'Roll Back') | Out-Null
}

# --- Updates from the project's GitHub releases ---
$script:updTask = $null
$script:updClient = $null
$script:updBusy = $false
$script:updManual = $false
$script:updRelease = $null

function ConvertTo-ReleaseVersion([string]$Tag) {
    if ($Tag -match '(\d+)\.(\d+)(?:\.(\d+))?(?:\.(\d+))?') {
        $parts = @($Matches[1], $Matches[2], $(if ($Matches[3]) { $Matches[3] } else { '0' }), $(if ($Matches[4]) { $Matches[4] } else { '0' }))
        return [version]($parts -join '.')
    }
    $null
}

function Set-UpdateLabel([string]$Text, $Color) {
    $lblUpd.Text = $Text
    $lblUpd.ForeColor = $Color
}

function Start-UpdateCheck([switch]$Manual) {
    if ($script:updBusy) { return }
    $script:updManual = [bool]$Manual
    Set-UpdateLabel "Installed: $(Get-InstalledEdition)  |  Checking GitHub..." $colMuted
    $btnUpdCheck.Enabled = $false
    if ($updateApi -notmatch '^https?://') {
        # Local JSON file (testing).
        try { Complete-UpdateCheck (Get-Content -LiteralPath $updateApi -Raw) }
        catch { Fail-UpdateCheck $_.Exception.Message }
        return
    }
    try {
        Add-Type -AssemblyName System.Net.Http
        $client = New-Object System.Net.Http.HttpClient
        $client.Timeout = [TimeSpan]::FromSeconds(15)
        $client.DefaultRequestHeaders.UserAgent.ParseAdd('larp-coop-launcher/4')
        $client.DefaultRequestHeaders.Accept.ParseAdd('application/vnd.github+json')
        $script:updClient = $client
        $script:updTask = $client.GetStringAsync($updateApi)
        $script:updBusy = $true
    } catch {
        Fail-UpdateCheck $_.Exception.Message
    }
}

# Called from the 1 s timer so the window never freezes while GitHub answers.
function Poll-UpdateCheck {
    if (-not $script:updBusy -or -not $script:updTask -or -not $script:updTask.IsCompleted) { return }
    $t = $script:updTask
    $script:updTask = $null
    $script:updBusy = $false
    try {
        if ($t.IsFaulted) {
            $e = $t.Exception.InnerException
            while ($e.InnerException) { $e = $e.InnerException }
            Fail-UpdateCheck $e.Message
        } elseif ($t.IsCanceled) {
            Fail-UpdateCheck 'GitHub did not answer in time'
        } else {
            Complete-UpdateCheck $t.Result
        }
    } catch {
        Fail-UpdateCheck $_.Exception.Message
    } finally {
        if ($script:updClient) { $script:updClient.Dispose(); $script:updClient = $null }
    }
}

function Fail-UpdateCheck([string]$Why) {
    $btnUpdCheck.Enabled = $true
    Set-UpdateLabel "Installed: $(Get-InstalledEdition)  |  Update check failed" $colRed
    if ($script:updManual) { Log-Msg "Update check failed: $Why" }
}

function Complete-UpdateCheck([string]$Json) {
    $btnUpdCheck.Enabled = $true
    $rel = $Json | ConvertFrom-Json
    $tag = [string]$rel.tag_name
    if (-not $tag) { throw 'GitHub answer had no release tag.' }
    $assets = @($rel.assets | ForEach-Object {
        [pscustomobject]@{ Name = [string]$_.name; Size = [long]$_.size; Url = [string]$_.browser_download_url }
    })
    $published = try { ([datetime]$rel.published_at).ToString('yyyy-MM-dd') } catch { '' }
    $script:updRelease = [pscustomobject]@{
        Tag       = $tag
        Version   = ConvertTo-ReleaseVersion $tag
        Page      = $(if ($rel.html_url) { [string]$rel.html_url } else { "https://github.com/$UPDATE_REPO/releases" })
        Published = $published
        Notes     = [string]$rel.body
        Pack      = $assets | Where-Object { $_.Name -eq 'larp-coop-mod-pack.zip' } | Select-Object -First 1
        Exe       = $assets | Where-Object { $_.Name -eq 'GTA6-Coop-Launcher.exe' } | Select-Object -First 1
    }
    Set-UpdateKeys @{ last_check = (Get-Date -Format s); latest_seen = $tag }

    $r = $script:updRelease
    $installedTag = Get-InstalledEdition
    $installedVer = ConvertTo-ReleaseVersion $installedTag
    $newer = $r.Version -and $installedVer -and ($r.Version -gt $installedVer)
    $skipped = ((Get-Val $script:updCfg 'skip_tag' '') -eq $tag)

    if (-not $newer) {
        Set-UpdateLabel "Installed: $installedTag  |  Up to date (latest $tag)" ([System.Drawing.Color]::FromArgb(88, 236, 152))
        $btnUpdInstall.Enabled = $false
        $btnUpdSkip.Enabled = $false
        if ($script:updManual) { Log-Msg "No update: the newest release is $tag (you have $installedTag)." }
        return
    }
    if (-not $r.Pack) {
        Set-UpdateLabel "Release $tag has no mod pack  |  see Release Page" $colAmber
        $btnUpdInstall.Enabled = $false
        Log-Msg "Release $tag is out, but it has no larp-coop-mod-pack.zip to install automatically."
        return
    }
    if ($skipped -and -not $script:updManual) {
        Set-UpdateLabel "Installed: $installedTag  |  $tag skipped" $colMuted
        $btnUpdInstall.Enabled = $true
        return
    }
    Set-UpdateLabel "UPDATE AVAILABLE: $tag ($published)  |  Installed: $installedTag" $colAmber
    $btnUpdInstall.Enabled = $true
    $btnUpdSkip.Enabled = $true
    Log-Msg "Update available: $tag ($published). Click 'Install Update' (a backup is made first)."
    if ($r.Notes) {
        $first = ($r.Notes -split "`r?`n" | Where-Object { $_.Trim() } | Select-Object -First 3) -join ' / '
        if ($first.Length -gt 200) { $first = $first.Substring(0, 200) + '...' }
        Log-Msg "  Notes: $first"
    }
    if ($chkUpdAutoInstall.Checked -and -not $skipped) {
        if (Get-Process -Name 'larp' -ErrorAction SilentlyContinue) {
            Log-Msg '  Auto-install waits until GTA VI is closed.'
        } else {
            try { Install-ReleaseUpdate -Auto } catch { Log-Msg "Auto-install failed: $($_.Exception.Message)" }
        }
    }
}

function Get-ReleaseAsset($Asset, [string]$OutFile) {
    if ($Asset.Url -notmatch '^https?://') {
        Copy-Item -LiteralPath $Asset.Url -Destination $OutFile -Force   # local file (testing)
    } else {
        Invoke-WebRequest -Uri $Asset.Url -OutFile $OutFile -UseBasicParsing -Headers @{ 'User-Agent' = 'larp-coop-launcher/4' }
    }
    $len = (Get-Item -LiteralPath $OutFile).Length
    if ($Asset.Size -gt 0 -and $len -ne $Asset.Size) {
        throw "$($Asset.Name) download is incomplete ($len of $($Asset.Size) bytes)."
    }
    $len
}

function Test-FileMagic([string]$Path, [byte[]]$Magic) {
    $fs = [System.IO.File]::OpenRead($Path)
    try {
        $buf = New-Object byte[] $Magic.Length
        $n = $fs.Read($buf, 0, $Magic.Length)
        if ($n -ne $Magic.Length) { return $false }
        for ($i = 0; $i -lt $Magic.Length; $i++) { if ($buf[$i] -ne $Magic[$i]) { return $false } }
        $true
    } finally { $fs.Dispose() }
}

function Install-ReleaseUpdate([switch]$Auto) {
    $r = $script:updRelease
    if (-not $r -or -not $r.Pack) { Log-Msg 'Nothing to install - click Check Now first.'; return }
    if (Get-Process -Name 'larp' -ErrorAction SilentlyContinue) {
        throw 'Close GTA VI (larp.exe) first before updating.'
    }
    if (-not $Auto) {
        $dl = "larp-coop-mod-pack.zip ($([Math]::Round($r.Pack.Size / 1KB)) KB)"
        if ($r.Exe) { $dl += ", GTA6-Coop-Launcher.exe ($([Math]::Round($r.Exe.Size / 1KB)) KB)" }
        $ans = [System.Windows.Forms.MessageBox]::Show(
            "Install $($r.Tag) from GitHub ($UPDATE_REPO)?`r`n`r`nDownloads: $dl`r`n`r`nThis replaces the co-op mod and the launcher. Your saves, name and settings are kept. Both players should be on the same version.`r`n`r`nA backup is made first. 'Roll Back Last Update' (or RESTORE.cmd in the backups folder) brings this version back.",
            "Install $($r.Tag)",
            [System.Windows.Forms.MessageBoxButtons]::YesNo,
            [System.Windows.Forms.MessageBoxIcon]::Question)
        if ($ans -ne [System.Windows.Forms.DialogResult]::Yes) { return }
    }

    Save-AllSettings
    $backupDir = New-InstallBackup "update-$($r.Tag)"
    $changed = $false
    $tmp = Join-Path $env:TEMP ('larp-upd-' + [guid]::NewGuid().ToString('n'))
    $zipFile = Join-Path $tmp 'larp-coop-mod-pack.zip'
    $extDir = Join-Path $tmp 'extract'
    New-Item -ItemType Directory -Force $tmp, $extDir | Out-Null
    try {
        # Download and check everything first, so a bad download never leaves a half-installed mod.
        Log-Msg "Downloading $($r.Tag) mod pack..."
        $len = Get-ReleaseAsset $r.Pack $zipFile
        if (-not (Test-FileMagic $zipFile ([byte[]](0x50, 0x4B)))) { throw 'The mod pack is not a ZIP file.' }
        Log-Msg "  Downloaded $([Math]::Round($len / 1KB, 1)) KB."
        Expand-Archive -LiteralPath $zipFile -DestinationPath $extDir -Force
        if (-not (Get-ChildItem -LiteralPath $extDir -Recurse -Filter 'coop_mod.dll' | Select-Object -First 1)) {
            throw 'The mod pack has no coop_mod.dll - nothing was changed.'
        }
        $exeTmp = $null
        if ($r.Exe) {
            $exeTmp = Join-Path $tmp 'GTA6-Coop-Launcher.exe'
            Log-Msg 'Downloading the new launcher exe...'
            $null = Get-ReleaseAsset $r.Exe $exeTmp
            if (-not (Test-FileMagic $exeTmp ([byte[]](0x4D, 0x5A)))) { throw 'The launcher download is not a Windows program - nothing was changed.' }
        }

        Log-Msg 'Installing...'
        $changed = $true
        $null = Install-ModPackFiles $extDir
        if ($exeTmp) {
            $exeDst = if ($launcherExe) { $launcherExe } else { Join-Path $Root 'GTA6-Coop-Launcher.exe' }
            Copy-Item -LiteralPath $exeTmp -Destination $exeDst -Force
            Log-Msg "  Installed $(Split-Path -Leaf $exeDst)"
        }
        Set-UpdateKeys @{ installed = $r.Tag; skip_tag = '' }
        Set-UpdateLabel "Installed: $($r.Tag)  |  Updated - reopen the launcher" ([System.Drawing.Color]::FromArgb(88, 236, 152))
        $btnUpdInstall.Enabled = $false
        $btnUpdSkip.Enabled = $false
        Log-Msg "SUCCESS: updated to $($r.Tag). Close and reopen the launcher."
        [System.Windows.Forms.MessageBox]::Show("Updated to $($r.Tag).`r`nClose and reopen the launcher to use it.", 'Update installed') | Out-Null
    } catch {
        if (-not $changed) {
            # Nothing was replaced, so this backup would only confuse Roll Back.
            Remove-Item -LiteralPath $backupDir -Recurse -Force -ErrorAction SilentlyContinue
        }
        throw
    } finally {
        Remove-Item -LiteralPath $tmp -Recurse -Force -ErrorAction SilentlyContinue
    }
    Refresh-Status
}

# --- Launch (normal or Safe Start) ---
function Start-Game([switch]$Safe) {
    Save-AllSettings
    $hasValidGame = $false
    if (Test-Path -LiteralPath $gameDirFile) {
        $gdCheck = (Get-Content -LiteralPath $gameDirFile -TotalCount 1).Trim()
        if ($gdCheck -and (Test-Path -LiteralPath (Join-Path $gdCheck 'game_scarlett_master.exe'))) { $hasValidGame = $true }
    }
    if (-not $hasValidGame) {
        if (-not (Find-ScarlettExeAuto)) {
            if (-not (Prompt-GameDir)) { return }
        }
    }
    if (-not (Test-Path -LiteralPath (Join-Path $binDir 'larp.exe'))) {
        Log-Msg 'bin\larp.exe missing — auto-downloading official larp release...'
        Install-LarpFromGitHub -ForceFull
        if (-not (Test-Path -LiteralPath (Join-Path $binDir 'larp.exe'))) { return }
    }

    $isSeriesS = ($cbConsole.SelectedIndex -eq 1)
    if ($rbSp.Checked) {
        $spScript = Join-Path $binDir 'launch.ps1'
        if ((Test-Path -LiteralPath $spScript) -and -not $Safe) {
            Log-Msg 'Launching SINGLEPLAYER (Main Save data\, co-op mod disabled)...'
            $argStr = "-NoProfile -ExecutionPolicy Bypass -File `"$spScript`"" + $(if ($isSeriesS) { ' -SeriesS' } else { '' })
            Start-Process powershell -ArgumentList $argStr -WorkingDirectory $Root -WindowStyle Minimized
        } else {
            Log-Msg $(if ($Safe) { 'SAFE START: Singleplayer (data\) with all mods switched off...' } else { 'Launching SINGLEPLAYER (Main Save data\)...' })
            $gd = (Get-Content -LiteralPath $gameDirFile -TotalCount 1).Trim()
            $title = Join-Path $gd 'game_scarlett_master.exe'
            $noMods = if ($Safe) { "`$env:LARP_NO_MODS='1'; " } else { '' }
            $cmd = "`$env:LARP_CACHE_DIR='$Root\cache'; `$env:LARP_DATA_DIR='$Root\data'; Remove-Item env:LARP_MOD_PROFILE -ErrorAction SilentlyContinue; $noMods`$env:LARP_FRAME_RATE='$($fpsMap[$cbFps.SelectedIndex])'; & '$binDir\larp.exe' run `"$title`" --execute $(if ($isSeriesS) { '--console series-s' } else { '' }) -- -skipToIIS"
            Start-Process powershell -ArgumentList "-NoProfile -ExecutionPolicy Bypass -Command `"$cmd`"" -WorkingDirectory $Root -WindowStyle Minimized
        }
        return
    }

    $coopDll = Join-Path $modsDir 'coop_mod.dll'
    $coopScript = Join-Path $binDir 'launch-coop.ps1'
    # Safe Start does not need the mod, so never download it for a safe launch.
    if (-not $Safe -and ((-not (Test-Path -LiteralPath $coopDll)) -or (-not (Test-Path -LiteralPath $coopScript)))) {
        $fid = Extract-DriveFileId $tbDrive.Text
        if ($fid) {
            Log-Msg 'Co-op Mod missing — auto-downloading from Google Drive before launch...'
            Install-ModFromDrive
        } else {
            throw 'Missing Co-op Mod and no Google Drive link is set in Section 4!'
        }
    }
    if (-not (Test-Path -LiteralPath $coopScript)) {
        throw 'Missing bin\launch-coop.ps1!'
    }
    $cleanName = Sanitize-PlayerName $tbName.Text $defaultUser
    if ($Safe) {
        Log-Msg "SAFE START: co-op profile (data-coop\) with the co-op mod switched OFF..."
    } else {
        Log-Msg "Launching ONLINE CO-OP as '$cleanName' (Isolated data-coop\ + Live Name HUD + F5 Menu)..."
    }
    $argStr = "-NoProfile -ExecutionPolicy Bypass -File `"$coopScript`" -Slot coop -PlayerName `"$cleanName`"" +
        $(if ($isSeriesS) { ' -SeriesS' } else { '' }) + $(if ($Safe) { ' -SafeMode' } else { '' })
    Start-Process powershell -ArgumentList $argStr -WorkingDirectory $Root -WindowStyle Minimized
}

# Tell the player about a crashed co-op session and point at Safe Start.
function Show-LastSessionHint {
    if (-not (Test-Path -LiteralPath $lastSessionIni)) { return }
    $ls = Read-SimpleIni $lastSessionIni
    if ($ls['exit_code'] -and $ls['exit_code'] -ne '0' -and $ls['safe_mode'] -ne 'on') {
        Log-Msg "[FAIL-SAFE] The last co-op session ended with error code $($ls['exit_code']) ($($ls['ended']))."
        Log-Msg '  If the co-op mod caused it, use SAFE START (mod off) to get into the game, then send logs\coop-mod.log.'
        $btnSafe.BackColor = [System.Drawing.Color]::FromArgb(150, 100, 20)
    }
}

# Writes one coop.ini key right away and pushes it to a running game.
function Set-CoopKeyLive([string]$Key, [string]$Value) {
    if ($script:suppressDbgEvents) { return }
    Write-KeyValuesPreserving $coopIni @{ $Key = $Value }
    if (Get-LiveModStatus) { [void](Send-ModCommand 'reload_config') }
}

function Install-ModFromDrive {
    Save-AllSettings
    $runningLarp = Get-Process -Name 'larp' -ErrorAction SilentlyContinue
    if ($runningLarp) {
        throw 'Close GTA VI (larp.exe) first before updating mods\coop_mod.dll!'
    }

    $fileId = Extract-DriveFileId $tbDrive.Text
    if (-not $fileId) {
        throw 'No valid Google Drive link or File ID set! Paste your shared Google Drive link in Section 4 first.'
    }

    Log-Msg "Downloading Co-op Mod Pack from Google Drive (ID=$fileId)..."
    $tmp = Join-Path $env:TEMP ('larp-gd-' + [guid]::NewGuid().ToString('n'))
    $zipFile = Join-Path $tmp 'larp-coop-mod-pack.zip'
    $extDir  = Join-Path $tmp 'extract'
    New-Item -ItemType Directory -Force $tmp, $extDir | Out-Null

    try {
        $byteLen = Download-DriveZip $fileId $zipFile
        Log-Msg "Downloaded $([Math]::Round($byteLen / 1KB, 1)) KB. Installing mod files (preserving your name & coop.ini)..."
        Expand-Archive -LiteralPath $zipFile -DestinationPath $extDir -Force

        $null = New-InstallBackup 'google-drive'
        $launcherUpdated = Install-ModPackFiles $extDir -ApplyHostSaveToCoop

        Log-Msg 'SUCCESS: Co-op Mod Pack updated from Google Drive!'
        if ($launcherUpdated) {
            Log-Msg '[NOTE] Launcher UI was updated too — reopen Play-GTA6.cmd anytime to use the latest UI.'
        }
    } finally {
        Remove-Item -LiteralPath $tmp -Recurse -Force -ErrorAction SilentlyContinue
    }
    Refresh-Status
}

function Run-FixEverything([switch]$QuietNoPrompt) {
    Log-Msg '=== Running Auto-Setup & Fix Everything ==='
    Save-AllSettings

    # 1. Verify or Auto-Find game_scarlett_master.exe
    $gameOk = $false
    if (Test-Path -LiteralPath $gameDirFile) {
        $gd = (Get-Content -LiteralPath $gameDirFile -TotalCount 1).Trim()
        if ($gd -and (Test-Path -LiteralPath (Join-Path $gd 'game_scarlett_master.exe'))) {
            $gameOk = $true
            $lblScarlettBadge.Text = 'Scarlett EXE linked (ready for larp)'
            $lblScarlettBadge.ForeColor = $colCyan
            Log-Msg "[OK] Scarlett EXE folder: $gd"
        }
    }
    if (-not $gameOk) {
        $gameOk = Find-ScarlettExeAuto
    }
    if (-not $gameOk -and -not $QuietNoPrompt) {
        Log-Msg '[!] Scarlett EXE not auto-found — opening file picker...'
        if (-not (Prompt-GameDir)) { Log-Msg '[INFO] Pick game_scarlett_master.exe before clicking PLAY GAME.' }
    }

    # 2. Ensure larp.exe exists (auto-download official GitHub release for GPU)
    if (-not (Test-Path -LiteralPath (Join-Path $binDir 'larp.exe'))) {
        Log-Msg "[!] bin\larp.exe missing — downloading official GitHub release for $gpuVendor..."
        Install-LarpFromGitHub -ForceFull
    } else {
        Log-Msg '[OK] bin\larp.exe is installed.'
    }

    # 3. Ensure coop_mod.dll exists (auto-download from Google Drive if URL/ID set)
    if (-not (Test-Path -LiteralPath (Join-Path $modsDir 'coop_mod.dll'))) {
        $fid = Extract-DriveFileId $tbDrive.Text
        if ($fid) {
            Log-Msg '[!] mods\coop_mod.dll missing — downloading automatically from Google Drive...'
            Install-ModFromDrive
        } else {
            Log-Msg '[WARN] mods\coop_mod.dll missing and no Google Drive link set yet.'
        }
    } else {
        Log-Msg '[OK] mods\coop_mod.dll is installed.'
    }

    # 4. Ensure isolated co-op save exists
    $coopSaves = Join-Multi @($Root, 'data-coop', '7952987A', 'saves')
    $clonePs   = Join-Path $binDir 'clone-save.ps1'
    if (-not (Test-Path -LiteralPath $coopSaves)) {
        if (Test-Path -LiteralPath $clonePs) {
            try {
                Log-Msg '[!] Cloning main save to isolated data-coop\ profile...'
                & $clonePs -Slot coop | ForEach-Object { Log-Msg "  $_" }
            } catch {
                Log-Msg "[INFO] No existing main save to clone yet ($($_.Exception.Message)) — game will start fresh in data-coop\."
            }
        }
    } else {
        Log-Msg '[OK] Isolated data-coop\ save profile is ready.'
    }

    # 5. Check firewall rule if hosting
    if ($cbRole.SelectedIndex -eq 0) {
        $fw = Get-NetFirewallRule -DisplayName 'larp Co-op UDP 27960' -ErrorAction SilentlyContinue
        if ($fw) {
            Log-Msg '[OK] Windows Firewall rule for Host UDP 27960 is active.'
        } else {
            Log-Msg '[TIP] Hosting mode: click "Allow Host Firewall (UDP 27960)" once so your friend can reach you.'
        }
    }

    Refresh-Status
    Log-Msg '=== Fix Everything complete! Ready to Play! ==='
}

# --- Wire Interactive Events ---
$tbName.Add_TextChanged({
    $lblHeaderPlayer.Text = "Player: $(Sanitize-PlayerName $tbName.Text $defaultUser)"
})

$cbRole.Add_SelectedIndexChanged({
    $isJoin = ($cbRole.SelectedIndex -eq 1)
    $btnClone.Text = if ($isJoin) { 'Use Host Save' } else { 'Reset Co-op Save' }
    if ($isJoin -and ($tbName.Text.Trim() -ieq 'Host' -or -not $tbName.Text.Trim())) {
        $tbName.Text = $defaultUser
        Log-Msg "Switched to Join mode — set Player Name to '$defaultUser' (edit anytime)."
    } elseif (-not $isJoin -and ($tbName.Text.Trim() -ieq 'Player2')) {
        $tbName.Text = $defaultUser
    }
    Refresh-LivePanel
})

$btnPlay.Add_Click({
    try { Start-Game }
    catch {
        Log-Msg "ERROR: $($_.Exception.Message)"
        [System.Windows.Forms.MessageBox]::Show($_.Exception.Message, 'Launch Error') | Out-Null
    }
})

$btnSafe.Add_Click({
    try { Start-Game -Safe }
    catch {
        Log-Msg "ERROR: $($_.Exception.Message)"
        [System.Windows.Forms.MessageBox]::Show($_.Exception.Message, 'Safe Start Error') | Out-Null
    }
})

# --- Card 5: updates, debug & fail-safe ---
$btnUpdCheck.Add_Click({ Start-UpdateCheck -Manual })

$btnUpdNotes.Add_Click({
    $url = if ($script:updRelease) { $script:updRelease.Page } else { "https://github.com/$UPDATE_REPO/releases" }
    Start-Process $url
})

$btnUpdInstall.Add_Click({
    try { Install-ReleaseUpdate }
    catch {
        Log-Msg "UPDATE FAILED: $($_.Exception.Message)"
        Log-Msg '  Nothing is lost: use Roll Back Last Update if the mod no longer starts.'
        [System.Windows.Forms.MessageBox]::Show($_.Exception.Message, 'Update failed') | Out-Null
    }
})

$btnUpdSkip.Add_Click({
    if (-not $script:updRelease) { return }
    Set-UpdateKeys @{ skip_tag = $script:updRelease.Tag }
    $btnUpdSkip.Enabled = $false
    Set-UpdateLabel "Installed: $(Get-InstalledEdition)  |  $($script:updRelease.Tag) skipped" $colMuted
    Log-Msg "Skipping $($script:updRelease.Tag). 'Check Now' still shows it."
})

$btnRollback.Add_Click({
    try { Restore-LastBackup }
    catch { Log-Msg "ROLL BACK FAILED: $($_.Exception.Message)" }
})

$chkUpdAuto.Add_CheckedChanged({ Save-UpdatePrefs })
$chkUpdAutoInstall.Add_CheckedChanged({ Save-UpdatePrefs })

$chkDbgPanel.Add_CheckedChanged({
    Set-CoopKeyLive 'debug_overlay' $(if ($chkDbgPanel.Checked) { 'on' } else { 'off' })
})
$chkDbgLog.Add_CheckedChanged({
    Set-CoopKeyLive 'log_level' $(if ($chkDbgLog.Checked) { 'debug' } else { 'info' })
})
$chkHostSync.Add_CheckedChanged({
    Set-CoopKeyLive 'sync_host_save' $(if ($chkHostSync.Checked) { 'on' } else { 'off' })
})

$btnResync.Add_Click({
    if (Send-ModCommand 'resync_peer') { Log-Msg '[LIVE] Asked the game to resync Player 2.' }
})

$btnModLog.Add_Click({
    $modLog = Join-Path $logsDir 'coop-mod.log'
    if (Test-Path -LiteralPath $modLog) { Start-Process notepad.exe -ArgumentList "`"$modLog`"" }
    else { Log-Msg 'logs\coop-mod.log does not exist yet (it appears after the first co-op launch).' }
})

$btnSaveCoop.Add_Click({
    Save-AllSettings -SyncLive
    Log-Msg "Saved settings (Player Name='$($tbName.Text)', Role=$(if ($cbRole.SelectedIndex -eq 1) { 'Join' } else { 'Host' }))."
    Refresh-LivePanel
})

$btnCopyInv.Add_Click({
    Save-AllSettings
    $st = Get-LiveModStatus
    $invite = if ($st -and $st.invite_string) {
        $st.invite_string
    } else {
        $ip = Get-LocalLanIp
        "${ip}:27960 | $($tbToken.Text.Trim())"
    }
    [System.Windows.Forms.Clipboard]::SetText($invite)
    Log-Msg "Copied Invite to clipboard: $invite"
    if (-not ($st -and $st.upnp_external)) {
        Log-Msg '[TIP] Once GTA VI is running in Host mode with UPnP, Copy Invite automatically uses your public WAN IP!'
    }
})

$btnPasteInv.Add_Click({
    try {
        $raw = [System.Windows.Forms.Clipboard]::GetText()
        if (-not $raw -or -not $raw.Trim()) {
            Log-Msg 'Clipboard is empty! Copy your friend''s "IP:PORT | TOKEN" invite first.'
            return
        }
        $trimmed = $raw.Trim()
        $parts = $trimmed -split '\|', 2
        $hostPart = $parts[0].Trim()
        $tokPart  = if ($parts.Count -ge 2) { $parts[1].Trim() } else { '' }
        if ($hostPart -notmatch '^[^:\s]+:\d{1,5}$') {
            Log-Msg "Clipboard text '$trimmed' is not a valid IP:PORT (or IP:PORT | TOKEN)."
            return
        }
        $tbHost.Text = $hostPart
        if ($tokPart) { $tbToken.Text = $tokPart }
        $cbRole.SelectedIndex = 1
        $chkAutoConn.Checked = $true
        Save-AllSettings -SyncLive
        Log-Msg "Applied Host Invite ($hostPart) and switched to Join mode!"
        if (Get-LiveModStatus) {
            [void](Send-ModCommand 'connect')
        }
    } catch {
        Log-Msg "Paste Invite failed: $($_.Exception.Message)"
    }
})

# Live Companion Controls
$btnLiveNet.Add_Click({
    $st = Get-LiveModStatus
    if (-not $st) { return }
    if ($st.net_active) {
        if (Send-ModCommand 'disconnect') { Log-Msg '[LIVE] Sent Disconnect to GTA VI.' }
    } else {
        Save-AllSettings -SyncLive
        if (Send-ModCommand 'connect') { Log-Msg '[LIVE] Sent Connect/Host to GTA VI.' }
    }
})

$btnLiveTp.Add_Click({
    if (Send-ModCommand 'teleport_peer') { Log-Msg '[LIVE] Sent Teleport to Peer.' }
})

$btnLiveCash.Add_Click({
    if (Send-ModCommand 'send_cash 1000') { Log-Msg '[LIVE] Sent $1,000 cash transfer to Peer.' }
})

$btnLiveMenu.Add_Click({
    if (Send-ModCommand 'toggle_menu') { Log-Msg '[LIVE] Toggled in-game F5 Co-op Menu.' }
})

$btnLiveSave.Add_Click({
    if (Send-ModCommand 'save_peer') { Log-Msg '[LIVE] Requested immediate Host P2 save flush.' }
})

$btnFindGame.Add_Click({ [void](Find-ScarlettExeAuto) })
$btnGameDir.Add_Click({ [void](Prompt-GameDir) })

$form.Add_DragEnter({
    param($s, $e)
    if ($e.Data.GetDataPresent([System.Windows.Forms.DataFormats]::FileDrop)) {
        $e.Effect = [System.Windows.Forms.DragDropEffects]::Copy
    }
})

$form.Add_DragDrop({
    param($s, $e)
    $dropped = $e.Data.GetData([System.Windows.Forms.DataFormats]::FileDrop)
    if ($dropped -and $dropped.Count -gt 0) {
        if (-not (Set-ScarlettExePath $dropped[0] -VerifyHash)) {
            Log-Msg "Dropped item did not contain game_scarlett_master.exe: $($dropped[0])"
        }
    }
})

$btnFixAll.Add_Click({
    try { Run-FixEverything }
    catch { Log-Msg "ERROR: $($_.Exception.Message)" }
})

$btnUpdLarp.Add_Click({
    try { Install-LarpFromGitHub }
    catch { Log-Msg "ERROR: $($_.Exception.Message)" }
})

$btnUpdMod.Add_Click({
    try { Install-ModFromDrive }
    catch { Log-Msg "ERROR: $($_.Exception.Message)" }
})

$btnClone.Add_Click({
    $toolsHostSave = Join-Multi @($toolsDir, 'host-save', '7952987A', 'saves')
    $isJoin = ($cbRole.SelectedIndex -eq 1)
    if ($isJoin -and (Test-Path -LiteralPath $toolsHostSave)) {
        $ans = [System.Windows.Forms.MessageBox]::Show(
            "Load the Host's default Story Save into data-coop\?`r`n(Gives you the Host's story state, Lucia at the house, & matching clothes. Your Singleplayer data\ save is never touched.)",
            'Use Host Story Save',
            [System.Windows.Forms.MessageBoxButtons]::YesNo
        )
        if ($ans -eq [System.Windows.Forms.DialogResult]::Yes) {
            try {
                if (Get-Process -Name 'larp' -ErrorAction SilentlyContinue) {
                    throw 'Close GTA VI (larp.exe) first before replacing saves.'
                }
                $coopSavesDst = Join-Multi @($Root, 'data-coop', '7952987A', 'saves')
                if (Test-Path -LiteralPath $coopSavesDst) { Remove-Item -LiteralPath $coopSavesDst -Recurse -Force }
                New-Item -ItemType Directory -Force $coopSavesDst | Out-Null
                Copy-Item -Path (Join-Path $toolsHostSave '*') -Destination $coopSavesDst -Recurse -Force
                Log-Msg 'Applied Host Story Save to data-coop\ (Lucia & Host unlocks ready!)'
                Refresh-Status
            } catch { Log-Msg "ERROR: $($_.Exception.Message)" }
        }
    } else {
        $ans = [System.Windows.Forms.MessageBox]::Show(
            "Overwrite data-coop\ with a fresh copy of your Singleplayer save (data\)?`r`nYour Singleplayer save is never modified.",
            'Reset Co-op Save',
            [System.Windows.Forms.MessageBoxButtons]::YesNo
        )
        if ($ans -eq [System.Windows.Forms.DialogResult]::Yes) {
            try {
                $clonePs = Join-Path $binDir 'clone-save.ps1'
                & $clonePs -Slot coop -Force | ForEach-Object { Log-Msg $_ }
                Refresh-Status
            } catch { Log-Msg "ERROR: $($_.Exception.Message)" }
        }
    }
})

$btnFirewall.Add_Click({
    try {
        Log-Msg 'Requesting Administrator permission to allow inbound UDP 27960...'
        $cmd = "netsh advfirewall firewall delete rule name=`"larp Co-op UDP 27960`" >nul 2>&1 & netsh advfirewall firewall add rule name=`"larp Co-op UDP 27960`" dir=in action=allow protocol=UDP localport=27960"
        Start-Process cmd.exe -ArgumentList "/c $cmd" -Verb RunAs -Wait
        Log-Msg 'Windows Firewall rule added for UDP 27960!'
    } catch { Log-Msg "Firewall setup cancelled or failed: $($_.Exception.Message)" }
})

$btnUpnpTest.Add_Click({
    $bot = Find-BotExe
    if (-not $bot) { Log-Msg 'coop-bot.exe not found yet — click "Update Mod (Google Drive)" first.'; return }
    Start-Process cmd.exe -ArgumentList "/k `"$bot`" --test-upnp --port 27960" -WorkingDirectory $Root
})

$btnBot.Add_Click({
    Save-AllSettings
    $bot = Find-BotExe
    if (-not $bot) { Log-Msg 'coop-bot.exe not found yet — click "Update Mod (Google Drive)" first.'; return }
    $tok = $tbToken.Text.Trim()
    Start-Process cmd.exe -ArgumentList "/k `"$bot`" --bot --target 127.0.0.1:27960 --token `"$tok`" --mode follow --name BotP2" -WorkingDirectory $Root
    Log-Msg 'Launched Solo Bot (BotP2) in follow mode.'
})

$btnLogs.Add_Click({
    Start-Process explorer.exe $logsDir
})

$btnClean.Add_Click({
    $ps = Join-Path $binDir 'cleanup-larp-folder.ps1'
    if (Test-Path -LiteralPath $ps) {
        try {
            & $ps -Root $Root | ForEach-Object { Log-Msg $_ }
        } catch { Log-Msg "Cleanup error: $($_.Exception.Message)" }
    } else {
        Log-Msg 'cleanup-larp-folder.ps1 not found.'
    }
})

$btnPack.Add_Click({
    Save-AllSettings
    $ps = Join-Path $binDir 'build-release-packs.ps1'
    if (Test-Path -LiteralPath $ps) {
        try {
            & $ps -Root $Root | ForEach-Object { Log-Msg $_ }
        } catch { Log-Msg "Packager error: $($_.Exception.Message)" }
    } else {
        Log-Msg 'build-release-packs.ps1 not found.'
    }
})

# --- Real-Time Companion Polling Timer (1 Hz) ---
$liveTimer = New-Object System.Windows.Forms.Timer
$liveTimer.Interval = 1000
$liveTimer.Add_Tick({
    Refresh-LivePanel
    Poll-UpdateCheck
})
$liveTimer.Start()

$form.Add_FormClosed({
    $liveTimer.Stop()
    $liveTimer.Dispose()
    if ($script:updClient) { $script:updClient.Dispose() }
})

$form.Add_Shown({
    $needsLarp = -not (Test-Path -LiteralPath (Join-Path $binDir 'larp.exe'))
    $needsMod  = (-not (Test-Path -LiteralPath (Join-Path $modsDir 'coop_mod.dll'))) -and ($null -ne (Extract-DriveFileId $tbDrive.Text))
    $needsGame = $true
    if (Test-Path -LiteralPath $gameDirFile) {
        $gd = (Get-Content -LiteralPath $gameDirFile -TotalCount 1).Trim()
        if ($gd -and (Test-Path -LiteralPath (Join-Path $gd 'game_scarlett_master.exe'))) { $needsGame = $false }
    }
    if ($needsLarp -or $needsMod -or $needsGame) {
        Log-Msg 'First-run auto-setup detected — automatically pulling missing components...'
        try { Run-FixEverything -QuietNoPrompt }
        catch { Log-Msg "Auto-setup note: $($_.Exception.Message)" }
    }
    Show-LastSessionHint
    if ($chkUpdAuto.Checked) { Start-UpdateCheck }
})

$script:suppressDbgEvents = $false
Refresh-Status
Refresh-LivePanel
Log-Msg "Launcher ready. Detected $gpuVendor ($gpuName) | Player: $initName."
Log-Msg 'Set your Player Name above, click "Save & Apply Live" anytime, or hit PLAY GAME!'
[void]$form.ShowDialog()
