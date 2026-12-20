<#
.SYNOPSIS
  Build the standalone downloadable Victor AI bundle (.zip + .msi) for Windows x64.

.DESCRIPTION
  Produces ready-to-run, zero-GitHub / zero-Python / zero-Rust / zero-VC++-redist
  installers under .\dist\:
    - .\dist\Victor-AI-Windows-x64\       (portable app folder)
    - .\dist\Victor-AI-Windows-x64.zip    (single-file website download; unzip & click Victor AI.cmd)
    - .\dist\Victor-AI-<Version>-x64.msi  (Windows Installer with Start Menu shortcut & PATH)
#>
param(
  [ValidatePattern('^3\.\d+\.\d+$')] [string] $PythonVersion = "3.13.17",
  [ValidatePattern('^[0-9a-fA-F]{64}$')] [string] $PythonSha256 = "9e35319bffedab8b36ad44d8f377cb4f1733bcec257a0b6d04d94f01486ddb38",
  [string] $HostPython = "",
  [string] $Version = "0.3.0",
  [string] $WixVersion = "5.0.2",
  [switch] $SkipMsi
)

$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"
Set-StrictMode -Version Latest
Add-Type -AssemblyName System.IO.Compression.FileSystem

$Here = $PSScriptRoot
$Root = (Resolve-Path -LiteralPath (Join-Path $Here "..")).Path
$DistRoot = Join-Path $Root "dist"
$BuildTmp = Join-Path $env:TEMP "victor-dist-work"
$Stage = Join-Path $DistRoot "Victor-AI-Windows-x64"

if (-not $HostPython) {
  foreach ($cand in @(
    "$env:LOCALAPPDATA\Programs\Python\Python313\python.exe",
    "python"
  )) {
    if ($cand -eq "python" -or (Test-Path -LiteralPath $cand)) {
      $HostPython = $cand
      break
    }
  }
}

function Import-VcVarsIfNeeded {
  if (Get-Command link.exe -ErrorAction SilentlyContinue) { return }
  foreach ($vc in @(
    "${env:ProgramFiles(x86)}\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat",
    "${env:ProgramFiles(x86)}\Microsoft Visual Studio\2022\Community\VC\Auxiliary\Build\vcvars64.bat",
    "${env:ProgramFiles}\Microsoft Visual Studio\2022\Community\VC\Auxiliary\Build\vcvars64.bat",
    "${env:ProgramFiles}\Microsoft Visual Studio\2022\Professional\VC\Auxiliary\Build\vcvars64.bat",
    "${env:ProgramFiles}\Microsoft Visual Studio\2022\Enterprise\VC\Auxiliary\Build\vcvars64.bat"
  )) {
    if (Test-Path -LiteralPath $vc) {
      $lines = cmd.exe /c "call `"$vc`" >nul 2>&1 && set"
      foreach ($line in $lines) {
        $eq = $line.IndexOf('=')
        if ($eq -gt 0) {
          $k = $line.Substring(0, $eq)
          $v = $line.Substring($eq + 1)
          [Environment]::SetEnvironmentVariable($k, $v, "Process")
        }
      }
      return
    }
  }
}

New-Item -ItemType Directory -Force -Path $DistRoot, $BuildTmp | Out-Null
if (Test-Path -LiteralPath $Stage) { Remove-Item -LiteralPath $Stage -Recurse -Force }
New-Item -ItemType Directory -Force -Path (Join-Path $Stage "bin"), (Join-Path $Stage "brain") | Out-Null

Write-Host "1/5 Building static-CRT Victor Windows binary (no VC++ runtime needed)..."
Import-VcVarsIfNeeded
$CargoTarget = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $env:TEMP "victor-cargo-target" }
New-Item -ItemType Directory -Force -Path $CargoTarget | Out-Null
$CargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $HOME ".cargo" }
$PrevTarget = $env:CARGO_TARGET_DIR
$PrevFlags = $env:RUSTFLAGS
try {
  $env:CARGO_TARGET_DIR = $CargoTarget
  $env:RUSTFLAGS = "-C target-feature=+crt-static --remap-path-prefix=$Root=victor --remap-path-prefix=$CargoHome=cargo"
  cargo build --locked --release --manifest-path (Join-Path $Root "clients\Cargo.toml") -p freefall-windows --bin freefall-windows --bin victor-ai
  if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }
} finally {
  $env:CARGO_TARGET_DIR = $PrevTarget
  $env:RUSTFLAGS = $PrevFlags
}

$BuiltExe = Join-Path $CargoTarget "release\freefall-windows.exe"
$BuiltGuiExe = Join-Path $CargoTarget "release\victor-ai.exe"
Copy-Item -LiteralPath $BuiltExe -Destination (Join-Path $Stage "bin\freefall-windows.exe") -Force
Copy-Item -LiteralPath $BuiltGuiExe -Destination (Join-Path $Stage "Victor AI.exe") -Force
New-Item -ItemType Directory -Force -Path (Join-Path $Root "bin") | Out-Null
Copy-Item -LiteralPath $BuiltExe -Destination (Join-Path $Root "bin\freefall-windows.exe") -Force

& $HostPython -I (Join-Path $Root "scripts\ci\check_msi.py") imports (Join-Path $Stage "bin\freefall-windows.exe")
if ($LASTEXITCODE -ne 0) { throw "freefall-windows.exe still depends on external Visual C++ runtime DLLs" }
& $HostPython -I (Join-Path $Root "scripts\ci\check_msi.py") imports (Join-Path $Stage "Victor AI.exe")
if ($LASTEXITCODE -ne 0) { throw "Victor AI.exe still depends on external Visual C++ runtime DLLs" }

Write-Host "2/5 Fetching & verifying PSF-signed embeddable Python $PythonVersion..."
$PythonUrl = "https://www.python.org/ftp/python/$PythonVersion/python-$PythonVersion-embed-amd64.zip"
$Archive = Join-Path $BuildTmp "python-$PythonVersion-embed-amd64.zip"
if (-not (Test-Path -LiteralPath $Archive) -or ((Get-FileHash -Algorithm SHA256 -LiteralPath $Archive).Hash -ne $PythonSha256.ToUpperInvariant())) {
  Invoke-WebRequest -Uri $PythonUrl -OutFile $Archive -UseBasicParsing
}
$Actual = (Get-FileHash -Algorithm SHA256 -LiteralPath $Archive).Hash
if ($Actual -ne $PythonSha256.ToUpperInvariant()) { throw "Python archive SHA-256 mismatch: $Actual vs $PythonSha256" }

$PyDir = Join-Path $Stage "brain\python"
function Get-FullDir([string] $Path) {
  [IO.Path]::GetFullPath($Path).Replace('/', '\').TrimEnd('\')
}
$PyDirFull = Get-FullDir $PyDir
if (Test-Path -LiteralPath $PyDir) { Remove-Item -LiteralPath $PyDir -Recurse -Force }
[System.IO.Compression.ZipFile]::ExtractToDirectory($Archive, $PyDir)
$Python = Join-Path $PyDir "python.exe"
if (-not (Test-Path -LiteralPath $Python)) { throw "embed-amd64 archive missing python.exe" }

$PsfName = "Python Software Foundation"
$PsfThumbprints = @(
  "BC3C0F36FC89EE2CAB2F6A91C724C8C0DB625032",
  "D168B1A7474EF0190D23B7CABEB4482986ED73F6",
  "36168EE17C1A240517388540C903BB6717DD2563"
)
$MsSigners = @{
  "2650247AC56048BC7928663C02733D25898A1D6E" = "Microsoft Windows Software Compatibility Publisher"
  "AD714D3C4B2B794A95441375C954130E9109EF4C" = "Microsoft Windows"
  "667BBA1E1F478221AA65DE4F75187A751B03A453" = "Microsoft Windows"
}
$MsFiles = @("vcruntime140.dll", "vcruntime140_1.dll")
$PeFilter = { $_.Extension -in @(".exe", ".dll", ".pyd") }
$SimpleName = [System.Security.Cryptography.X509Certificates.X509NameType]::SimpleName
$PyBinaries = @(Get-ChildItem -LiteralPath $PyDir -Recurse -File | Where-Object $PeFilter)
foreach ($f in $PyBinaries) {
  $sig = Get-AuthenticodeSignature -LiteralPath $f.FullName
  $cert = $sig.SignerCertificate
  $cn = if ($cert) { $cert.GetNameInfo($SimpleName, $false) } else { "" }
  $thumb = if ($cert) { $cert.Thumbprint.ToUpperInvariant() } else { "" }
  if ($MsFiles -ccontains $f.Name -and (Get-FullDir $f.DirectoryName) -eq $PyDirFull) {
    $ok = $sig.Status -eq "Valid" -and $MsSigners.ContainsKey($thumb) -and $cn -ceq $MsSigners[$thumb]
  } else {
    $ok = $sig.Status -eq "Valid" -and $cn -ceq $PsfName -and $PsfThumbprints -ccontains $thumb
  }
  if (-not $ok) { throw "unexpected Python binary signature on $($f.Name): $($sig.Status) '$cn' ($thumb)" }
}

$Pth = @(Get-ChildItem -LiteralPath $PyDir -Filter "python*._pth")
if ($Pth.Count -ne 1) { throw "expected single python*._pth, found $($Pth.Count)" }
$StdlibZip = $Pth[0].BaseName + ".zip"
Set-Content -LiteralPath $Pth[0].FullName -Encoding ascii -Value @($StdlibZip, ".", "Lib\site-packages", "import site")
$SitePackages = Join-Path $PyDir "Lib\site-packages"
New-Item -ItemType Directory -Force -Path $SitePackages | Out-Null

Write-Host "3/5 Installing relocatable Victor Brain into bundled Python..."
$Want = ($PythonVersion -split '\.')[0..1] -join '.'
$HostMinor = (& $HostPython -c "import sys; print('%d.%d' % sys.version_info[:2])").Trim()
if ($LASTEXITCODE -ne 0 -or $HostMinor -ne $Want) {
  throw "HostPython ($HostPython, $HostMinor) must match embedded Python ($Want)"
}

$Lock = Join-Path $Root "scripts\brain-lock-windows.txt"
$LockTool = Join-Path $Root "scripts\dmg_brain.py"
Get-ChildItem env: | Where-Object { $_.Name -like "PIP_*" } | ForEach-Object { Remove-Item -LiteralPath "env:$($_.Name)" }
$env:PIP_CONFIG_FILE = "nul"
$env:PIP_NO_INPUT = "1"
& $HostPython -I $LockTool check-lock --target windows
if ($LASTEXITCODE -ne 0) { throw "brain-lock-windows.txt mismatch" }

$BuildVenv = Join-Path $BuildTmp "build-venv"
if (Test-Path -LiteralPath $BuildVenv) { Remove-Item -LiteralPath $BuildVenv -Recurse -Force }
& $HostPython -I -m venv $BuildVenv
if ($LASTEXITCODE -ne 0) { throw "cannot create build venv" }
$Pip = Join-Path $BuildVenv "Scripts\python.exe"
$Common = @("-I", "-m", "pip", "install", "--disable-pip-version-check", "--no-cache-dir", "--no-compile", "--no-warn-script-location", "--no-deps")
$Locked = @("--require-hashes", "--only-binary", ":all:", "--index-url", "https://pypi.org/simple", "-r", $Lock)
& $Pip @Common @Locked
if ($LASTEXITCODE -ne 0) { throw "pip install locked dependencies into build venv failed" }
& $Pip -I -m pip check
if ($LASTEXITCODE -ne 0) { throw "pip check failed" }
& $Pip @Common @Locked --target $SitePackages
if ($LASTEXITCODE -ne 0) { throw "pip install locked dependencies into stage failed" }
& $Pip @Common --target $SitePackages --no-build-isolation --no-index $Root
if ($LASTEXITCODE -ne 0) { throw "pip install Victor Brain package failed" }
Remove-Item -LiteralPath $BuildVenv -Recurse -Force

Get-ChildItem -LiteralPath $SitePackages -Recurse -Filter "direct_url.json" | Remove-Item -Force
foreach ($Pattern in @("setuptools", "setuptools-*.dist-info", "_distutils_hack", "distutils-precedence.pth",
    "adodbapi", "isapi", "pythonwin", "win32com", "win32comext", "pythoncom.py",
    "win32\Demos", "win32\test", "win32\scripts", "win32\include", "win32\libs")) {
  foreach ($Item in @(Get-Item -Path (Join-Path $SitePackages $Pattern) -ErrorAction SilentlyContinue)) {
    Remove-Item -LiteralPath $Item.FullName -Recurse -Force
  }
}
$Win32Keep = @("win32api.pyd", "win32job.pyd", "_win32sysloader.pyd")
$Win32Dir = Join-Path $SitePackages "win32"
foreach ($Item in @(Get-ChildItem -LiteralPath $Win32Dir -File | Where-Object $PeFilter | Where-Object { $Win32Keep -notcontains $_.Name }) +
    @(Get-ChildItem -LiteralPath (Join-Path $SitePackages "pywin32_system32") -File -Filter "pythoncom*.dll")) {
  Remove-Item -LiteralPath $Item.FullName -Force
}
foreach ($Scripts in @((Join-Path $SitePackages "bin"), (Join-Path $PyDir "Scripts"))) {
  if (Test-Path -LiteralPath $Scripts) { Remove-Item -LiteralPath $Scripts -Recurse -Force }
}
Get-ChildItem -LiteralPath $PyDir -Recurse -Directory -Filter "__pycache__" | Remove-Item -Recurse -Force
& $Python -I -B -m compileall -f -q -j 0 --invalidation-mode unchecked-hash -s $PyDir -p "brain\python" (Join-Path $PyDir "Lib")
if ($LASTEXITCODE -ne 0) { throw "compileall failed" }
& $Python -I -B -c "import freefall, pywintypes, win32api, win32con, win32job, mcp.os.win32.utilities; print('bundled brain ok')"
if ($LASTEXITCODE -ne 0) { throw "bundled brain import smoke test failed" }

Write-Host "4/5 Adding Victor launchers & creating standalone .zip..."
$LaunchCmd = @"
@echo off
setlocal
start "" "%~dp0bin\freefall-windows.exe" --gui --mode drive
"@
[IO.File]::WriteAllText((Join-Path $Stage "Victor AI.cmd"), ($LaunchCmd -replace "`r?`n", "`r`n"), [Text.Encoding]::ASCII)

$BrainCmd = @"
@echo off
"%~dp0brain\python\python.exe" -I -B -m freefall.cli serve %*
"@
[IO.File]::WriteAllText((Join-Path $Stage "Victor AI Brain.cmd"), ($BrainCmd -replace "`r?`n", "`r`n"), [Text.Encoding]::ASCII)

$QuickStart = @"
VICTOR AI - Portable Windows x64 App (by Dharmik)
=================================================

No Python, Git, Rust, or Visual Studio installation needed!

How to run:
1. Extract the whole Victor-AI-Windows-x64 folder anywhere (Desktop, Downloads, C:\Victor).
2. Double-click "Victor AI.exe" (zero console window).
   Victor silently runs its bundled Python brain in the background.
3. In Victor Setup (opens automatically on first launch):
   - Click "Get Free Key" for a Google AI Studio key (or set Ollama for 100% local)
   - Paste it into "API Key (optional)"
   - Click "Save Settings" (and optionally "Pin Shortcut" for Desktop + Start Menu icons)
4. Click "Live" to talk hands-free, or type a command and press Enter!
   - Ctrl + Shift + Space toggles the Victor bar.
   - Esc twice stops any running task immediately.

Smart App Control note:
If Windows 11 Smart App Control blocks an unsigned binary, use the MSI/signed host
or check Windows Security -> App & browser control -> Smart App Control.
"@
[IO.File]::WriteAllText((Join-Path $Stage "QUICK-START.txt"), ($QuickStart -replace "`r?`n", "`r`n"), [Text.Encoding]::ASCII)
Copy-Item -LiteralPath (Join-Path $Root "LICENSE") -Destination (Join-Path $Stage "LICENSE.txt") -Force

$ZipPath = Join-Path $DistRoot "Victor-AI-Windows-x64.zip"
if (Test-Path -LiteralPath $ZipPath) { Remove-Item -LiteralPath $ZipPath -Force }
[System.IO.Compression.ZipFile]::CreateFromDirectory($Stage, $ZipPath, [System.IO.Compression.CompressionLevel]::Optimal, $true)
$ZipHash = (Get-FileHash -Algorithm SHA256 -LiteralPath $ZipPath).Hash
Write-Host "Built ZIP: $ZipPath (SHA256: $ZipHash)"

$HasDotnetSdk = $false
if (-not $SkipMsi -and (Get-Command dotnet -ErrorAction SilentlyContinue)) {
  $Sdks = @(dotnet --list-sdks 2>$null)
  if ($LASTEXITCODE -eq 0 -and $Sdks.Count -gt 0) { $HasDotnetSdk = $true }
}
if ($HasDotnetSdk) {
  Write-Host "5/5 Building Windows Installer (.msi) with WiX $WixVersion..."
  $Tools = Join-Path $BuildTmp ("wix-" + [Uri]::EscapeDataString($WixVersion))
  if (-not (Test-Path -LiteralPath (Join-Path $Tools "wix.exe"))) {
    dotnet tool install --tool-path $Tools wix --version $WixVersion
    if ($LASTEXITCODE -ne 0) { throw "cannot install WiX $WixVersion" }
  }
  $Wix = Join-Path $Tools "wix.exe"
  $UiExt = "WixToolset.UI.wixext/$WixVersion"
  $WxsPath = Join-Path $BuildTmp "VictorAI.wxs"
  $LicenseRtf = Join-Path $BuildTmp "license.rtf"
  $LicenseText = [IO.File]::ReadAllText((Join-Path $Root "LICENSE"))
  $Body = $LicenseText.Replace('\', '\\').Replace('{', '\{').Replace('}', '\}') -replace "`r?`n", "\par`r`n"
  [IO.File]::WriteAllText($LicenseRtf, "{\rtf1\ansi\deff0{\fonttbl{\f0 Tahoma;}}\f0\fs16 " + $Body + "}", [Text.Encoding]::ASCII)

  $Wxs = @"
<Wix xmlns="http://wixtoolset.org/schemas/v4/wxs"
     xmlns:ui="http://wixtoolset.org/schemas/v4/wxs/ui">
  <Package
      Name="Victor AI"
      Manufacturer="Dharmik"
      Version="$Version"
      UpgradeCode="D9F1A8E2-7B40-4E8B-91D3-5A6C2E1F0942"
      Scope="perMachine"
      Compressed="yes">
    <MajorUpgrade DowngradeErrorMessage="A newer version of Victor AI is already installed." />
    <MediaTemplate EmbedCab="yes" />
    <Property Id="ARPURLINFOABOUT" Value="https://github.com/dharmik122333/VICTOR-AI-" />
    <Property Id="ARPHELPLINK" Value="https://github.com/dharmik122333/VICTOR-AI-/issues" />

    <StandardDirectory Id="ProgramFiles64Folder">
      <Directory Id="INSTALLFOLDER" Name="Victor AI" />
    </StandardDirectory>

    <ComponentGroup Id="Staged" Directory="INSTALLFOLDER">
      <Files Include="`$(var.StageDir)\**" />
    </ComponentGroup>

    <Component Id="PathEntry" Directory="INSTALLFOLDER" Guid="9E74B1A0-3C21-4D88-902F-6A12D8F41B35">
      <Environment Id="VictorPath" Name="PATH" Value="[INSTALLFOLDER]bin" Permanent="no" Part="last" Action="set" System="yes" />
    </Component>

    <StandardDirectory Id="ProgramMenuFolder">
      <Component Id="StartMenuEntry" Guid="6C48D922-1F0E-4A3B-B571-8E30C4D27F19">
        <Shortcut Id="VictorStart"
                  Name="Victor AI"
                  Description="Launch Victor AI for Windows"
                  Target="[INSTALLFOLDER]bin\freefall-windows.exe"
                  Arguments="--gui --mode drive"
                  WorkingDirectory="INSTALLFOLDER" />
        <RegistryValue Root="HKCU" Key="Software\VictorAI" Name="StartMenuEntry" Type="integer" Value="1" KeyPath="yes" />
      </Component>
    </StandardDirectory>

    <Feature Id="Main" Title="Victor AI" Level="1">
      <ComponentGroupRef Id="Staged" />
      <ComponentRef Id="PathEntry" />
      <ComponentRef Id="StartMenuEntry" />
    </Feature>

    <ui:WixUI Id="WixUI_Minimal" />
    <WixVariable Id="WixUILicenseRtf" Value="`$(var.LicenseRtf)" />
    <SetProperty Id="WIXUI_EXITDIALOGOPTIONALTEXT"
                 Value="Victor AI is installed in [INSTALLFOLDER]. Launch from Start Menu: Victor AI."
                 After="CostFinalize"
                 Sequence="ui" />
  </Package>
</Wix>
"@
  [IO.File]::WriteAllText($WxsPath, $Wxs, [Text.Encoding]::UTF8)
  $MsiPath = Join-Path $DistRoot "Victor-AI-$Version-x64.msi"
  Push-Location -LiteralPath $BuildTmp
  try {
    & $Wix extension add $UiExt
    if ($LASTEXITCODE -ne 0) { throw "cannot add $UiExt" }
    & $Wix build $WxsPath -arch x64 -ext $UiExt -d "StageDir=$Stage" -d "LicenseRtf=$LicenseRtf" -o $MsiPath
    if ($LASTEXITCODE -ne 0) { throw "wix build failed" }
  } finally {
    Pop-Location
  }
  $MsiHash = (Get-FileHash -Algorithm SHA256 -LiteralPath $MsiPath).Hash
  Write-Host "Built MSI: $MsiPath (SHA256: $MsiHash)"
} else {
  Write-Host "5/5 .NET SDK not installed; skipped .msi (.zip bundle is ready at $ZipPath)."
}
