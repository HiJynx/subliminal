# Builds the Windows installer: dist\Subliminal-<version>-x64-setup.exe
# Requires Rust (MSVC toolchain) and NSIS 3 (https://nsis.sourceforge.io, or `choco install nsis`).
$ErrorActionPreference = "Stop"
$root = Resolve-Path "$PSScriptRoot\..\.."
Set-Location $root

$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.*)"' | Select-Object -First 1).Matches.Groups[1].Value
cargo build --release --locked
if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }

$makensis = (Get-Command makensis -ErrorAction SilentlyContinue).Source
if (-not $makensis) { $makensis = "${env:ProgramFiles(x86)}\NSIS\makensis.exe" }
if (-not (Test-Path $makensis)) { throw "makensis not found; install NSIS 3" }

New-Item -ItemType Directory -Force -Path dist | Out-Null
& $makensis /V2 "/DVERSION=$version" "/DSRCDIR=$root" "/DEXE=$root\target\release\subliminal.exe" "/DOUTDIR=$root\dist" packaging\windows\subliminal.nsi
if ($LASTEXITCODE -ne 0) { throw "makensis failed" }
Write-Host "built dist\Subliminal-$version-x64-setup.exe"
