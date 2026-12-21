<#
.SYNOPSIS
  Incremental updater for existing Victor AI Windows installs.

.DESCRIPTION
  Downloads ONLY changed or missing files from the Victor update manifest,
  verifies every file's SHA-256 before replacing it, and NEVER touches user
  settings, API keys, custom Orb logos, app name, or memory/routines under
  %USERPROFILE%\.freefall\ or %USERPROFILE%\.config\freefall\.
#>
param(
  [string] $BaseUrl = "https://raw.githubusercontent.com/dharmik122333/VICTOR-AI-/main/website/updates",
  [string] $InstallDir = ""
)

$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"

if (-not $InstallDir) {
  $candidates = @(
    $PSScriptRoot,
    (Join-Path $env:USERPROFILE "Desktop\Victor-AI-Windows-x64"),
    (Join-Path $env:USERPROFILE "Downloads\Victor-AI-Windows-x64"),
    "C:\Victor\Victor-AI-Windows-x64",
    "C:\Victor"
  )
  foreach ($c in $candidates) {
    if ($c -and (Test-Path -LiteralPath (Join-Path $c "Victor AI.exe"))) {
      $InstallDir = $c
      break
    }
  }
}

if (-not $InstallDir -or -not (Test-Path -LiteralPath (Join-Path $InstallDir "Victor AI.exe"))) {
  $InstallDir = Read-Host "Enter your existing Victor-AI-Windows-x64 folder path"
}
if (-not (Test-Path -LiteralPath $InstallDir)) {
  throw "Folder not found: $InstallDir"
}

Write-Host "Checking for incremental Victor AI updates..."
$manifestUrl = "$($BaseUrl.TrimEnd('/'))/manifest.json"
$manifest = Invoke-RestMethod -Uri $manifestUrl -UseBasicParsing
Write-Host "Latest version: $($manifest.version) ($($manifest.files.Count) tracked files)"

$updated = 0
$skipped = 0

foreach ($entry in $manifest.files) {
  $rel = $entry.path.Replace('/', '\')
  $target = Join-Path $InstallDir $rel
  $need = $true
  if (Test-Path -LiteralPath $target) {
    $localHash = (Get-FileHash -Algorithm SHA256 -LiteralPath $target).Hash.ToUpperInvariant()
    if ($localHash -eq $entry.sha256.ToUpperInvariant()) {
      $need = $false
    }
  }
  if (-not $need) {
    $skipped++
    continue
  }

  $parent = Split-Path -Parent $target
  if (-not (Test-Path -LiteralPath $parent)) {
    New-Item -ItemType Directory -Force -Path $parent | Out-Null
  }
  $encodedRel = ($entry.path -split '/' | ForEach-Object { [Uri]::EscapeDataString($_) }) -join '/'
  $fileUrl = "$($BaseUrl.TrimEnd('/'))/files/$encodedRel"
  $tmp = "$target.updating"
  Write-Host "Downloading modified file: $($entry.path) ($($entry.size) bytes)..."
  Invoke-WebRequest -Uri $fileUrl -OutFile $tmp -UseBasicParsing
  $actualHash = (Get-FileHash -Algorithm SHA256 -LiteralPath $tmp).Hash.ToUpperInvariant()
  if ($actualHash -ne $entry.sha256.ToUpperInvariant()) {
    Remove-Item -LiteralPath $tmp -Force -ErrorAction SilentlyContinue
    throw "SHA-256 mismatch on $($entry.path): expected $($entry.sha256), got $actualHash"
  }
  Move-Item -LiteralPath $tmp -Destination $target -Force
  $updated++
}

Write-Host "Update complete! Updated: $updated file(s), unchanged/skipped: $skipped file(s)."
Write-Host "All API keys, settings, custom logo, app name, and memory files were preserved."
