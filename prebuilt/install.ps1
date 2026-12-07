# Ставит prebuilt\coop_mod.dll в папку mods эмулятора Larp.
# Запускать через УСТАНОВИТЬ-МОД.bat в корне репозитория (после каждого Pull в GitHub Desktop).
param([switch]$Reset)

$ErrorActionPreference = 'Stop'
$here = $PSScriptRoot
$dll = Join-Path $here 'coop_mod.dll'
$saved = Join-Path $here 'install-path.txt'

function Fail($msg) {
    Write-Host ''
    Write-Host $msg -ForegroundColor Red
    exit 1
}

function Resolve-Mods($folder) {
    if (-not $folder) { return $null }
    $folder = $folder.Trim().Trim('"').TrimEnd('\')
    if (-not (Test-Path -LiteralPath $folder -PathType Container)) { return $null }
    if ((Split-Path -Leaf $folder) -ieq 'mods') { return $folder }
    if (Test-Path -LiteralPath (Join-Path $folder 'mods') -PathType Container) { return (Join-Path $folder 'mods') }
    if (Test-Path -LiteralPath (Join-Path $folder 'bin\larp.exe')) {
        $m = Join-Path $folder 'mods'
        New-Item -ItemType Directory -Force -Path $m | Out-Null
        return $m
    }
    return $null
}

if (-not (Test-Path -LiteralPath $dll)) { Fail 'Нет prebuilt\coop_mod.dll. Сделай Pull в GitHub Desktop ещё раз.' }

$mods = $null
if (-not $Reset -and (Test-Path -LiteralPath $saved)) {
    $mods = Resolve-Mods (Get-Content -LiteralPath $saved -Raw)
}
if (-not $mods) {
    foreach ($guess in @("$env:USERPROFILE\Documents\runtimes\Larp", "$env:USERPROFILE\Desktop\Larp", "C:\Larp", "D:\Larp")) {
        $m = Resolve-Mods $guess
        if ($m) {
            $answer = Read-Host "Нашёл Larp: $m  - ставить сюда? (Enter = да, n = выбрать другую папку)"
            if ($answer -notmatch '^[nNнН]') { $mods = $m }
            break
        }
    }
}
if (-not $mods) {
    Add-Type -AssemblyName System.Windows.Forms
    $dlg = New-Object System.Windows.Forms.FolderBrowserDialog
    $dlg.Description = 'Выбери папку Larp (в ней есть bin\larp.exe) или её папку mods'
    if ($dlg.ShowDialog() -ne [System.Windows.Forms.DialogResult]::OK) { Fail 'Папка не выбрана, ничего не поставлено.' }
    $mods = Resolve-Mods $dlg.SelectedPath
    if (-not $mods) { Fail "В $($dlg.SelectedPath) нет ни mods, ни bin\larp.exe. Выбери папку Larp." }
}
Set-Content -LiteralPath $saved -Value $mods -Encoding UTF8

if (Get-Process -Name larp -ErrorAction SilentlyContinue) {
    Fail 'Игра (larp.exe) сейчас запущена. Закрой её и запусти установку снова.'
}

$target = Join-Path $mods 'coop_mod.dll'
$original = Join-Path $mods 'coop_mod.dll.original'
if ((Test-Path -LiteralPath $target) -and -not (Test-Path -LiteralPath $original)) {
    Copy-Item -LiteralPath $target -Destination $original
    Write-Host "Старый мод сохранён как $original"
}
Copy-Item -LiteralPath $dll -Destination $target -Force
if ((Get-FileHash -LiteralPath $dll).Hash -ne (Get-FileHash -LiteralPath $target).Hash) { Fail 'Копия не совпала с оригиналом - попробуй ещё раз.' }

Write-Host ''
Write-Host "Готово: $target" -ForegroundColor Green
$ver = Join-Path $here 'VERSION.txt'
if (Test-Path -LiteralPath $ver) { Write-Host ''; Get-Content -LiteralPath $ver -Encoding UTF8 | Select-Object -First 12 | ForEach-Object { Write-Host $_ } }
Write-Host ''
Write-Host 'НЕ нажимай в лаунчере пака "Update Mod (Google Drive)" и не включай авто-установку - они вернут старый мод.' -ForegroundColor Yellow
