<#
.SYNOPSIS
  Sign and RFC 3161 timestamp Victor AI Windows binaries using signtool.exe.

.DESCRIPTION
  Supports either a PFX certificate file (-PfxPath) or a certificate thumbprint
  in the Windows CurrentUser/LocalMachine certificate store (-CertThumbprint).
  Verifies that every target binary reports Authenticode Status == Valid.

.EXAMPLE
  .\scripts\sign-victor.ps1 -PfxPath C:\certs\victor.pfx -PfxPassword $env:PFX_PASS `
    .\dist\Victor-AI-Windows-x64\Victor AI.exe .\dist\Victor-AI-Windows-x64\bin\freefall-windows.exe

.EXAMPLE
  .\scripts\sign-victor.ps1 -CertThumbprint "ABCDEF..." .\dist\Victor-AI-Windows-x64\Victor AI.exe
#>
param(
  [string] $PfxPath = "",
  [string] $PfxPassword = "",
  [string] $CertThumbprint = "",
  [string] $TimestampUrl = "http://timestamp.digicert.com",
  [Parameter(Mandatory = $true, ValueFromRemainingArguments = $true)]
  [string[]] $Files
)

$ErrorActionPreference = "Stop"

function Find-SignTool {
  $cmd = Get-Command signtool.exe -ErrorAction SilentlyContinue
  if ($cmd) { return $cmd.Source }
  $kits = Join-Path ${env:ProgramFiles(x86)} "Windows Kits\10\bin"
  if (Test-Path -LiteralPath $kits) {
    $found = Get-ChildItem -LiteralPath $kits -Recurse -Filter "signtool.exe" -ErrorAction SilentlyContinue |
      Where-Object { $_.FullName -match "\\x64\\signtool\.exe$" } |
      Sort-Object FullName -Descending |
      Select-Object -First 1
    if ($found) { return $found.FullName }
  }
  throw "signtool.exe not found. Install the Windows 10/11 SDK."
}

if (-not $PfxPath -and -not $CertThumbprint) {
  throw "Provide either -PfxPath or -CertThumbprint (self-signed certs do NOT pass Smart App Control)."
}
if ($PfxPath -and -not (Test-Path -LiteralPath $PfxPath)) {
  throw "Certificate file not found: $PfxPath"
}

$SignTool = Find-SignTool

foreach ($file in $Files) {
  if (-not (Test-Path -LiteralPath $file)) {
    throw "Target binary not found: $file"
  }
  $args = @("sign", "/fd", "SHA256", "/tr", $TimestampUrl, "/td", "SHA256")
  if ($PfxPath) {
    $args += @("/f", $PfxPath)
    if ($PfxPassword) { $args += @("/p", $PfxPassword) }
  } else {
    $args += @("/sha1", $CertThumbprint)
  }
  $args += @("/d", "Victor AI", "/du", "https://github.com/dharmik122333/VICTOR-AI-", $file)

  Write-Host "Signing $file..."
  & $SignTool @args
  if ($LASTEXITCODE -ne 0) {
    throw "signtool failed for $file (exit $LASTEXITCODE)"
  }

  $sig = Get-AuthenticodeSignature -LiteralPath $file
  if ($sig.Status -ne "Valid") {
    throw "Signature verification failed for ${file}: $($sig.Status) ($($sig.StatusMessage))"
  }
  Write-Host "Verified Valid signature on $file (Signer: $($sig.SignerCertificate.Subject))"
}
