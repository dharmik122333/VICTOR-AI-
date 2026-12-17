# One-step Windows setup for Victor AI
param(
    [switch]$WithOfflineVoice
)

$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $PSScriptRoot
Set-Location $Root

Write-Host "==> Checking Python..." -ForegroundColor Cyan
$PyCmd = $null
foreach ($candidate in @("py -3.13", "py -3.12", "python")) {
    try {
        $ver = Invoke-Expression "$candidate --version" 2>$null
        if ($LASTEXITCODE -eq 0 -and $ver -match "Python 3\.(12|13)\.") {
            $PyCmd = $candidate
            break
        }
    } catch {}
}
if (-not $PyCmd) {
    throw "Python 3.12 or 3.13 is required for Victor on Windows (local-stt wheels). Install Python 3.13 first."
}
Write-Host "Using $PyCmd"

if (-not (Test-Path ".venv\Scripts\python.exe")) {
    Write-Host "==> Creating .venv..." -ForegroundColor Cyan
    Invoke-Expression "$PyCmd -m venv .venv"
}

Write-Host "==> Installing Victor Python brain + dependencies..." -ForegroundColor Cyan
& .\.venv\Scripts\python.exe -m pip install --upgrade pip
& .\.venv\Scripts\python.exe -m pip install -e ".[dev,local-stt]"

if ($WithOfflineVoice) {
    Write-Host "==> Downloading offline speech model (parakeet:v3)..." -ForegroundColor Cyan
    & .\.venv\Scripts\python.exe -m freefall speech-model install parakeet:v3
}

Write-Host "==> Building Victor Windows desktop client (release)..." -ForegroundColor Cyan
$ShortTarget = Join-Path $env:TEMP "victor-cargo-target"
$env:CARGO_TARGET_DIR = $ShortTarget

& cargo build --release --manifest-path "$Root\clients\Cargo.toml" --package freefall-windows --locked
if ($LASTEXITCODE -ne 0) {
    throw "Cargo build failed. Make sure Rust (msvc toolchain) and Visual Studio 2022 Build Tools + Windows SDK are installed."
}

New-Item -ItemType Directory -Force -Path "$Root\bin" | Out-Null
Copy-Item -Force "$ShortTarget\release\freefall-windows.exe" "$Root\bin\freefall-windows.exe"

Write-Host ""
Write-Host "Done! Victor is ready at $Root\bin\freefall-windows.exe" -ForegroundColor Green
Write-Host "Next:"
Write-Host "  1. Set your API key once:  setx GEMINI_API_KEY `"your-key-here`""
Write-Host "  2. Open a new terminal and run:  .\victor.cmd"
