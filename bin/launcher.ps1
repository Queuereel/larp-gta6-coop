# The launcher window: the options of options.ini as choices, then starts the game as
# series-x.cmd or series-s.cmd would. Started by launcher.cmd in the package's folder.
# Everything it changes is written to options.ini (its comments are kept), so the .cmd files
# and the window always agree.
param([string]$Root = (Split-Path -Parent $PSScriptRoot), [switch]$NoStart)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
[System.Windows.Forms.Application]::EnableVisualStyles()

$ini = Join-Path $Root 'options.ini'
$state = Join-Path $Root 'launcher.ini'

# --- options.ini: read and write single `key = value` lines, keeping everything else ---
function Read-Options {
    $o = @{}
    if (Test-Path $ini) {
        foreach ($line in Get-Content $ini) {
            $t = ($line -replace '[;#].*$', '').Trim()
            if (-not $t) { continue }
            $k, $v = $t -split '=', 2 | ForEach-Object { $_.Trim().ToLowerInvariant() }
            if ($null -ne $v) { $o[$k] = $v }
        }
    }
    $o
}
function Write-Options([hashtable]$values) {
    $lines = if (Test-Path $ini) { [System.Collections.Generic.List[string]](Get-Content $ini) } else { [System.Collections.Generic.List[string]]::new() }
    foreach ($k in $values.Keys) {
        $set = "$k = $($values[$k])"
        $at = -1
        for ($i = 0; $i -lt $lines.Count; $i++) {
            if ($lines[$i] -match "^\s*$([regex]::Escape($k))\s*=") { $at = $i; break }
        }
        if ($at -ge 0) { $lines[$at] = $set } else { $lines.Add($set) }
    }
    Set-Content -Path $ini -Value $lines -Encoding utf8
}

# --- the card, for the hint and "Auto" ---
$card = try {
    Get-CimInstance Win32_VideoController | Where-Object { $_.Name -notmatch 'Basic|Virtual|Remote' } | Select-Object -First 1
} catch { $null }
$gpu = if ($card) { $card.Name } else { 'unknown' }
$driver = if ($card) { $card.DriverVersion } else { '' }
$isRdna2 = $gpu -match 'RX\s*6\d{3}'
$isAmd = $gpu -match 'AMD|Radeon'

$opt = Read-Options
function Get-Opt([string]$k, [string]$fallback) { if ($opt.ContainsKey($k)) { $opt[$k] } else { $fallback } }
$console = 'x'
if (Test-Path $state) {
    $saved = (Get-Content $state -TotalCount 1).Trim()
    if ($saved -in 'x', 's') { $console = $saved }
}

# --- the window ---
$form = New-Object System.Windows.Forms.Form
$form.Text = 'larp-amd launcher'
$form.StartPosition = 'CenterScreen'
$form.FormBorderStyle = 'FixedDialog'
$form.MaximizeBox = $false
$form.Font = New-Object System.Drawing.Font('Segoe UI', 9)
$form.ClientSize = New-Object System.Drawing.Size(520, 470)

$y = 12
function Add-Label([string]$text, [int]$top, [int]$left = 14, [int]$width = 490, [bool]$dim = $false) {
    $l = New-Object System.Windows.Forms.Label
    $l.Text = $text
    $l.Location = New-Object System.Drawing.Point($left, $top)
    $l.Size = New-Object System.Drawing.Size($width, 18)
    if ($dim) { $l.ForeColor = [System.Drawing.Color]::DimGray }
    $form.Controls.Add($l)
    $l
}
function Add-Choice([string]$label, [object[]]$items, [int]$selected, [string]$hint) {
    Add-Label $label ($script:y + 3) 14 200 | Out-Null
    $c = New-Object System.Windows.Forms.ComboBox
    $c.DropDownStyle = 'DropDownList'
    $c.Location = New-Object System.Drawing.Point(220, $script:y)
    $c.Size = New-Object System.Drawing.Size(285, 24)
    foreach ($i in $items) { [void]$c.Items.Add($i[0]) }
    $c.SelectedIndex = [Math]::Max(0, $selected)
    $form.Controls.Add($c)
    if ($hint) {
        $h = Add-Label $hint ($script:y + 26) 220 290 $true
        $h.Size = New-Object System.Drawing.Size(290, 32)
        $script:y += 64
    } else { $script:y += 32 }
    $c
}
function Index-Of([object[]]$items, [string]$value) {
    for ($i = 0; $i -lt $items.Count; $i++) { if ($items[$i][1] -eq $value) { return $i } }
    0
}

$cardText = "Graphics card: $gpu" + $(if ($driver) { " (driver $driver)" } else { '' })
if ($isRdna2) { $cardText += '  (RX 6000: the crash fix is on with Auto)' }
$card = Add-Label $cardText $y
$card.Font = New-Object System.Drawing.Font('Segoe UI', 9, [System.Drawing.FontStyle]::Bold)
$y += 28

$consoles = @(, @('Xbox Series X', 'x')) + , @('Xbox Series S (less video memory)', 's')
$cConsole = Add-Choice 'Console' $consoles (Index-Of $consoles $console) ''

$rates = @(@('30 (the game''s own)', '30'), @('40', '40'), @('60', '60'))
$cRate = Add-Choice 'Frame rate' $rates (Index-Of $rates (Get-Opt 'frame_rate' '60')) ''

$heap = @(@('Auto (on for RX 6000)', 'default'), @('On', 'on'), @('Off', 'off'))
$cHeap = Add-Choice 'AMD crash fix' $heap (Index-Of $heap (Get-Opt 'heap_first_lane' 'default')) 'On: also try it with an RX 7000/9000 that crashes while playing. A change compiles all shaders again.'

$mouse = @(@('Off', 'off'), @('On (1:1 mouse camera, keys from bindings.ini)', 'on'))
$cMouse = Add-Choice 'Mouse and keyboard (Darner)' $mouse (Index-Of $mouse (Get-Opt 'darner_mouse' 'off')) ''

$waves = @(@('Auto', 'default'), @('32', '32'), @('64', '64'))
$cWave = Add-Choice 'Shader wave width' $waves (Index-Of $waves (Get-Opt 'wave_lanes' 'default')) 'A change compiles all shaders again (20 to 30 min).'

$fg = @(@('Auto (newest)', 'default'), @('3.1', '3.1'), @('4.0', '4.0'))
$cFg = Add-Choice 'FSR frame generation version' $fg (Index-Of $fg (Get-Opt 'fsr_fg_version' 'default')) 'RX 9000 with a black picture and frame generation: try 3.1.'

$debug = @(@('Off', 'off'), @('On (only to send a crash log)', 'on'))
$cDebug = Add-Choice 'GPU crash data' $debug (Index-Of $debug (Get-Opt 'gpu_debug' 'off')) 'Costs some speed. Turn on to send logs\play.log after a crash.'

Add-Label 'Upscaler, frame generation and resolution are set in the game (F10).' $y 14 490 $true | Out-Null
$y += 30

function Save-Choices {
    $values = [ordered]@{
        frame_rate      = $rates[$cRate.SelectedIndex][1]
        heap_first_lane = $heap[$cHeap.SelectedIndex][1]
        darner_mouse    = $mouse[$cMouse.SelectedIndex][1]
        wave_lanes      = $waves[$cWave.SelectedIndex][1]
        fsr_fg_version  = $fg[$cFg.SelectedIndex][1]
        gpu_debug       = $debug[$cDebug.SelectedIndex][1]
    }
    Write-Options $values
    Set-Content -Path $state -Value $consoles[$cConsole.SelectedIndex][1] -Encoding ascii
}

$start = New-Object System.Windows.Forms.Button
$start.Text = 'Start game'
$start.Location = New-Object System.Drawing.Point(300, $y)
$start.Size = New-Object System.Drawing.Size(100, 30)
$start.Add_Click({
    Save-Choices
    if (-not (Test-Path (Join-Path $Root 'game-dir.txt'))) {
        [System.Windows.Forms.MessageBox]::Show('Run configure.cmd once first (it asks for the game''s folder).', 'larp-amd') | Out-Null
        return
    }
    if (-not $NoStart) {
        $cmd = if ($consoles[$cConsole.SelectedIndex][1] -eq 's') { 'series-s.cmd' } else { 'series-x.cmd' }
        Start-Process -FilePath (Join-Path $Root $cmd) -WorkingDirectory $Root
    }
    $form.Close()
})
$form.Controls.Add($start)

$save = New-Object System.Windows.Forms.Button
$save.Text = 'Save'
$save.Location = New-Object System.Drawing.Point(410, $y)
$save.Size = New-Object System.Drawing.Size(95, 30)
$save.Add_Click({ Save-Choices; [System.Windows.Forms.MessageBox]::Show('Saved to options.ini.', 'larp-amd') | Out-Null })
$form.Controls.Add($save)

$logs = New-Object System.Windows.Forms.Button
$logs.Text = 'Open logs folder'
$logs.Location = New-Object System.Drawing.Point(14, $y)
$logs.Size = New-Object System.Drawing.Size(130, 30)
$logs.Add_Click({
    $dir = Join-Path $Root 'logs'
    New-Item -ItemType Directory -Force $dir | Out-Null
    Start-Process explorer.exe $dir
})
$form.Controls.Add($logs)

$zip = New-Object System.Windows.Forms.Button
$zip.Text = 'Zip logs for a report'
$zip.Location = New-Object System.Drawing.Point(150, $y)
$zip.Size = New-Object System.Drawing.Size(140, 30)
$zip.Add_Click({
    # logs\*.log, options.ini and the game's settings in one zip, the Windows user name taken out
    $tmp = Join-Path $env:TEMP ('larp-logs-' + [guid]::NewGuid().ToString('n'))
    New-Item -ItemType Directory -Force $tmp | Out-Null
    $files = @(Get-ChildItem (Join-Path $Root 'logs') -Filter *.log -ErrorAction SilentlyContinue)
    $files += @(Get-Item (Join-Path $Root 'options.ini') -ErrorAction SilentlyContinue)
    $files += @(Get-ChildItem (Join-Path $Root 'data') -Recurse -Include settings.ini, crashes.log -ErrorAction SilentlyContinue)
    foreach ($f in $files) {
        $text = [IO.File]::ReadAllText($f.FullName)
        $text = $text.Replace("\Users\$env:USERNAME", '\Users\<user>').Replace("/Users/$env:USERNAME", '/Users/<user>')
        [IO.File]::WriteAllText((Join-Path $tmp $f.Name), $text)
    }
    $made = Join-Path $Root ('larp-logs-' + (Get-Date -Format 'yyyyMMdd-HHmmss') + '.zip')
    if ($files.Count -gt 0) {
        Compress-Archive -Path (Join-Path $tmp '*') -DestinationPath $made -Force
        Start-Process explorer.exe "/select,`"$made`""
    } else {
        [System.Windows.Forms.MessageBox]::Show('No logs yet: start the game once.', 'larp-amd') | Out-Null
    }
    Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
})
$form.Controls.Add($zip)

$form.AcceptButton = $start
$form.ClientSize = New-Object System.Drawing.Size(520, ($y + 44))
[void]$form.ShowDialog()
