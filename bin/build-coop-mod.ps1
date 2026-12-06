# Builds the Milestone 0 larp co-op Rust workspace (coop_mod.dll + coop-bot.exe),
# runs unit tests, and installs outputs into mods\coop_mod.dll and coop-bot.exe.
$ErrorActionPreference = 'Stop'

$bin  = $PSScriptRoot
$here = Split-Path -Parent $bin
$tools = Join-Path $here 'tools'
$src  = Join-Path $tools 'coop-src'
if (-not (Test-Path (Join-Path $src 'Cargo.toml'))) {
    $src = Join-Path $here 'coop-src'
}

if (-not (Test-Path (Join-Path $src 'Cargo.toml'))) {
    throw "Missing Rust workspace at $src"
}

# Make sure default rustup location is on PATH even if installed recently
$cargoBin = Join-Path (Join-Path $env:USERPROFILE '.cargo') 'bin'
if ((Test-Path $cargoBin) -and ($env:PATH -notlike "*$cargoBin*")) {
    $env:PATH = "$cargoBin;$env:PATH"
}

$cargo = Get-Command cargo -ErrorAction SilentlyContinue
if (-not $cargo) {
    Write-Host ""
    Write-Host "Rust (cargo) is not installed or not on PATH." -ForegroundColor Yellow
    Write-Host "Install it once with:"
    Write-Host "  winget install Rustlang.Rustup" -ForegroundColor Cyan
    Write-Host "  (or download rustup-init.exe from https://rustup.rs )"
    Write-Host "You also need Visual Studio Build Tools ('Desktop development with C++') for the MSVC linker."
    Write-Host "After installing, re-run build-coop-mod.cmd."
    exit 1
}

Write-Host "Using: $(& cargo --version) / $(& rustc --version)"
Write-Host ""

Push-Location $src
try {
    Write-Host "[1/3] Running unit tests (coop-proto)..." -ForegroundColor Cyan
    & cargo test
    if ($LASTEXITCODE -ne 0) { throw "cargo test failed (exit $LASTEXITCODE)" }

    Write-Host ""
    Write-Host "[2/3] Building release binaries (coop_mod.dll + coop-bot.exe)..." -ForegroundColor Cyan
    & cargo build --release
    if ($LASTEXITCODE -ne 0) { throw "cargo build --release failed (exit $LASTEXITCODE)" }
} finally {
    Pop-Location
}

Write-Host ""
Write-Host "[3/3] Installing binaries..." -ForegroundColor Cyan
$releaseDir = Join-Path (Join-Path $src 'target') 'release'
$dllSrc = Join-Path $releaseDir 'coop_mod.dll'
$botSrc = Join-Path $releaseDir 'coop-bot.exe'
$lchSrc = Join-Path $releaseDir 'GTA6-Coop-Launcher.exe'

if (-not (Test-Path $dllSrc)) { throw "Expected DLL not found: $dllSrc" }
if (-not (Test-Path $botSrc)) { throw "Expected bot binary not found: $botSrc" }

$modsDir = Join-Path $here 'mods'
New-Item -ItemType Directory -Force $modsDir, $tools | Out-Null

$dllDst = Join-Path $modsDir 'coop_mod.dll'
$botDst = if (Test-Path (Join-Path $tools 'coop-src')) { Join-Path $tools 'coop-bot.exe' } else { Join-Path $here 'coop-bot.exe' }
$lchDst = Join-Path $here 'GTA6-Coop-Launcher.exe'

Copy-Item -LiteralPath $dllSrc -Destination $dllDst -Force
Copy-Item -LiteralPath $botSrc -Destination $botDst -Force
if (Test-Path $lchSrc) {
    Copy-Item -LiteralPath $lchSrc -Destination $lchDst -Force
}

Write-Host "  Installed: $dllDst" -ForegroundColor Green
Write-Host "  Installed: $botDst" -ForegroundColor Green
if (Test-Path $lchDst) {
    Write-Host "  Installed: $lchDst" -ForegroundColor Green
}
Write-Host ""
Write-Host "Build complete! Next steps to test:" -ForegroundColor Green
Write-Host "  1. Run test-coop-upnp.cmd      (tests router UPnP + external IP, no game needed)"
Write-Host "  2. Run series-x-coop.cmd       (boots isolated co-op GTA VI with mods\coop_mod.dll)"
Write-Host "  3. Run run-coop-bot.cmd        (connects synthetic Player 2 bot to live coop_mod.dll)"
Write-Host "  4. Press F8 in-game or run watch-coop-log.cmd to view live telemetry + PE section map"
Write-Host "  5. Run build-friend-zip.cmd    (packages compiled DLL + bot + AI installer into dist\)"
