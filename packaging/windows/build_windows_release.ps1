# BornoFlow Windows Release Builder
# Builds bornoflow-windows.exe (--release), packages Portable ZIP, and compiles Inno Setup installer.

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

$ScriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$RepoRoot = (Resolve-Path (Join-Path $ScriptDir "..\..")).Path
$DistDir = Join-Path $RepoRoot "dist"
$StagingRoot = Join-Path $DistDir "staging"
$PortableDir = Join-Path $StagingRoot "BornoFlow-Portable"
$PortableZip = Join-Path $DistDir "BornoFlow-1.0.0-windows-portable.zip"
$SetupExe = Join-Path $DistDir "BornoFlow-Setup-1.0.0.exe"
$BaseDb = Join-Path $RepoRoot "assets\dict\borno_base.db"
$LicenseFile = Join-Path $RepoRoot "LICENSE"
$IssFile = Join-Path $ScriptDir "bornoflow.iss"

Write-Host "=== BornoFlow Windows Release Build (v1.0.0) ==="

if (-not (Test-Path $BaseDb)) {
    throw "Missing dictionary database at $BaseDb. Run data-pipeline/fetch_sources.py and build_db.py first."
}

# 1. Build native Windows release binary
Write-Host "[1/4] Building platform-windows in --release mode..."
Push-Location (Join-Path $RepoRoot "platform-windows")
try {
    cargo build --release
    if ($LASTEXITCODE -ne 0) { throw "cargo build --release failed ($LASTEXITCODE)" }
} finally {
    Pop-Location
}
$BuiltExe = Join-Path $RepoRoot "platform-windows\target\release\bornoflow-windows.exe"
if (-not (Test-Path $BuiltExe)) { throw "Expected binary missing: $BuiltExe" }

# 2. Stage isolated Portable folder & verify adjacent DB resolution
Write-Host "[2/4] Staging portable package..."
if (Test-Path $PortableDir) { Remove-Item -Recurse -Force $PortableDir }
New-Item -ItemType Directory -Force -Path (Join-Path $PortableDir "assets\dict") | Out-Null

$StagedExe = Join-Path $PortableDir "bornoflow.exe"
Copy-Item -Force $BuiltExe $StagedExe
Copy-Item -Force $BaseDb (Join-Path $PortableDir "assets\dict\borno_base.db")
Copy-Item -Force $LicenseFile (Join-Path $PortableDir "LICENSE")

$ReadmeTxt = @"
BornoFlow v1.0.0 - Smart Offline Bengali Keyboard (Portable)
Author: Benojir (https://github.com/Benojir/BornoFlow)
License: MIT

How to run:
  Double-click bornoflow.exe (keeps assets\dict\borno_base.db alongside it).

Controls:
  F12 or Ctrl+Space       Toggle Bangla / English
  1-5 (while composing)   Select candidate
  Up/Down/Tab             Cycle candidates / Next-Word predictions
  Esc                     Commit raw English word (or hide popup)
  :hasi / :smile          Offline emoji search
  Ctrl+Alt+Shift+Esc      Emergency exit (unhooks immediately)
  Right-click tray icon   Settings, Bangla Numerals (0-9), Reload, Exit

User settings and learned vocabulary are stored locally in:
  %LOCALAPPDATA%\BornoFlow\
"@
Set-Content -Path (Join-Path $PortableDir "README.txt") -Value $ReadmeTxt -Encoding UTF8

# Isolated resolution check: run from $env:TEMP with NO BORNOFLOW_BASE_DB set.
Write-Host "  Verifying isolated bornoflow.exe discovers adjacent assets\dict\borno_base.db..."
$ProbeDir = Join-Path $env:TEMP ("bornoflow_portable_probe_" + [Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $ProbeDir | Out-Null
$ProbeUserDb = Join-Path $ProbeDir "borno_user.db"
$PrevBaseDb = $env:BORNOFLOW_BASE_DB
$PrevUserDb = $env:BORNOFLOW_USER_DB
$ProbeProc = $null
try {
    Remove-Item Env:BORNOFLOW_BASE_DB -ErrorAction SilentlyContinue
    $env:BORNOFLOW_USER_DB = $ProbeUserDb
    $ProbeProc = Start-Process -FilePath $StagedExe -WorkingDirectory $ProbeDir -PassThru
    Start-Sleep -Milliseconds 1800
    if ($ProbeProc.HasExited) {
        throw "Portable bornoflow.exe exited early (code $($ProbeProc.ExitCode))."
    }
    if (-not (Test-Path $ProbeUserDb)) {
        throw "Portable bornoflow.exe did not initialize BORNOFLOW_USER_DB (base DB lookup likely failed)."
    }
    Write-Host "  [OK] Isolated portable executable opened adjacent borno_base.db cleanly."
} finally {
    if ($null -ne $ProbeProc -and -not $ProbeProc.HasExited) {
        Stop-Process -Id $ProbeProc.Id -Force -ErrorAction SilentlyContinue
        Start-Sleep -Milliseconds 400
    }
    if ($null -ne $PrevBaseDb) { $env:BORNOFLOW_BASE_DB = $PrevBaseDb } else { Remove-Item Env:BORNOFLOW_BASE_DB -ErrorAction SilentlyContinue }
    if ($null -ne $PrevUserDb) { $env:BORNOFLOW_USER_DB = $PrevUserDb } else { Remove-Item Env:BORNOFLOW_USER_DB -ErrorAction SilentlyContinue }
    if (Test-Path $ProbeDir) { Remove-Item -Recurse -Force $ProbeDir -ErrorAction SilentlyContinue }
}

# 3. Create Portable ZIP
Write-Host "[3/4] Creating portable ZIP..."
if (Test-Path $PortableZip) { Remove-Item -Force $PortableZip }
Compress-Archive -Path "$PortableDir\*" -DestinationPath $PortableZip -CompressionLevel Optimal

# 4. Detect Inno Setup 6 (ISCC.exe) and compile Setup installer
Write-Host "[4/4] Building Inno Setup installer..."
$Iscc = $null
$Cmd = Get-Command ISCC.exe -ErrorAction SilentlyContinue
if ($null -ne $Cmd) {
    $Iscc = $Cmd.Source
} else {
    foreach ($candidate in @(
        "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe",
        "$env:ProgramFiles\Inno Setup 6\ISCC.exe",
        "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe"
    )) {
        if ($candidate -and (Test-Path $candidate)) {
            $Iscc = $candidate
            break
        }
    }
}

if ($null -eq $Iscc) {
    Write-Warning "ISCC.exe (Inno Setup 6) not found. Portable ZIP built; install Inno Setup 6 to build Setup EXE."
} else {
    Write-Host "  Using ISCC: $Iscc"
    & $Iscc $IssFile
    if ($LASTEXITCODE -ne 0) { throw "ISCC.exe failed ($LASTEXITCODE)" }
}

Write-Host ""
Write-Host "=== Release Artifacts ==="
foreach ($artifact in @($PortableZip, $SetupExe)) {
    if (Test-Path $artifact) {
        $f = Get-Item $artifact
        Write-Host ("  {0} ({1:N2} MB)" -f $f.FullName, ($f.Length / 1MB))
    }
}
