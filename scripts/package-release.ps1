#Requires -Version 5.1
<#
.SYNOPSIS
Package a portable Windows x64 release archive of G27 Hub with SHA-256 checksum.

.DESCRIPTION
Stages:
  target\<Configuration>\g27hub.exe,
  runtime\* (prebuilt driver binaries and scripts),
  assets\G27Hub.ico + G27Hub.png + G27Hub-preview.png,
  README.md (as README_G27Hub.ru.md), CHANGELOG.md, LICENSE, THIRD_PARTY_NOTICES.md
into dist\G27Hub-v<Version>-win-x64\ and compresses it to
dist\G27Hub-v<Version>-win-x64.zip. A dist\SHA256SUMS.txt file is written.

This script does NOT build the executable or run tests. Run
`cargo build --release --locked` (or .\build.ps1) first.

.PARAMETER Version
Release version. Defaults to the version in Cargo.toml.

.PARAMETER Configuration
Cargo build profile: Release (default) or Debug.

.PARAMETER OutputDir
Output directory; relative paths are resolved from the repository root. Default: dist.
#>
[CmdletBinding()]
param(
    [string]$Version,
    [ValidateSet('Release', 'Debug')]
    [string]$Configuration = 'Release',
    [string]$OutputDir = 'dist'
)

$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path

if (-not $Version) {
    $manifest = Join-Path $root 'Cargo.toml'
    $match = Select-String -Path $manifest -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1
    if (-not $match) { throw "Cannot read version from $manifest" }
    $Version = $match.Matches[0].Groups[1].Value
}

if ($Version -notmatch '^\d+\.\d+\.\d+([\-+][0-9A-Za-z\.-]+)?$') {
    throw "Invalid version string: $Version"
}

$profileDir = $Configuration.ToLowerInvariant()
$exe = Join-Path $root "target\$profileDir\g27hub.exe"
if (-not (Test-Path -LiteralPath $exe)) {
    throw "Built executable not found: $exe. Run 'cargo build --release --locked' first."
}

$outRoot = if ([System.IO.Path]::IsPathRooted($OutputDir)) { $OutputDir } else { Join-Path $root $OutputDir }
New-Item -ItemType Directory -Force -Path $outRoot | Out-Null

$stageName = "G27Hub-v$Version-win-x64"
$stage = Join-Path $outRoot $stageName
if (Test-Path -LiteralPath $stage) { Remove-Item -LiteralPath $stage -Recurse -Force }
New-Item -ItemType Directory -Force -Path $stage | Out-Null

# 1. Hub executable
Copy-Item -LiteralPath $exe -Destination (Join-Path $stage 'G27Hub.exe')

# 2. Runtime driver files / helper scripts
$runtime = Join-Path $root 'runtime'
if (-not (Test-Path -LiteralPath $runtime)) { throw "runtime directory missing: $runtime" }
$requiredRuntime = @(
    'g27ffb.dll', 'g27ffb32.dll', 'g27ctl.exe', 'g27test.exe',
    'setup.ps1', 'uninstall.ps1', 'watch.ps1', 'README.ru.md'
)
foreach ($name in $requiredRuntime) {
    if (-not (Test-Path -LiteralPath (Join-Path $runtime $name))) {
        throw "Missing runtime asset: $name"
    }
}
Get-ChildItem -LiteralPath $runtime -File | Where-Object { $_.Name -ne 'README.md' } | ForEach-Object {
    Copy-Item -LiteralPath $_.FullName -Destination (Join-Path $stage $_.Name) -Force
}

# 3. Assets and documentation
foreach ($asset in @('G27Hub.ico', 'G27Hub.png', 'G27Hub-preview.png')) {
    $src = Join-Path $root "assets\$asset"
    if (Test-Path -LiteralPath $src) {
        Copy-Item -LiteralPath $src -Destination (Join-Path $stage $asset) -Force
    }
}
$docMap = @{
    'README.md'             = 'README_G27Hub.ru.md'
    'CHANGELOG.md'          = 'CHANGELOG.md'
    'LICENSE'               = 'LICENSE'
    'THIRD_PARTY_NOTICES.md' = 'THIRD_PARTY_NOTICES.md'
}
foreach ($srcName in $docMap.Keys) {
    $src = Join-Path $root $srcName
    if (Test-Path -LiteralPath $src) {
        Copy-Item -LiteralPath $src -Destination (Join-Path $stage $docMap[$srcName]) -Force
    }
}
foreach ($docName in @('CONTRIBUTING.md', 'SECURITY.md', 'CODE_OF_CONDUCT.md')) {
    $src = Join-Path $root $docName
    if (Test-Path -LiteralPath $src) {
        Copy-Item -LiteralPath $src -Destination (Join-Path $stage $docName) -Force
    }
}

# Keep README links valid inside the portable archive: docs, driver source and assets.
$docs = Join-Path $root 'docs'
if (Test-Path -LiteralPath $docs) {
    Copy-Item -LiteralPath $docs -Destination (Join-Path $stage 'docs') -Recurse -Force
}
$driver = Join-Path $root 'driver'
if (Test-Path -LiteralPath $driver) {
    Copy-Item -LiteralPath $driver -Destination (Join-Path $stage 'driver') -Recurse -Force
}
$stageAssets = Join-Path $stage 'assets'
New-Item -ItemType Directory -Force -Path $stageAssets | Out-Null
foreach ($asset in @('G27Hub.ico', 'G27Hub.png', 'G27Hub-preview.png')) {
    $src = Join-Path $root "assets\$asset"
    if (Test-Path -LiteralPath $src) {
        Copy-Item -LiteralPath $src -Destination (Join-Path $stageAssets $asset) -Force
    }
}

$builtAt = [DateTime]::UtcNow.ToString('yyyy-MM-ddTHH:mm:ssZ')
@(
    "G27 Hub $Version"
    "Build profile: $Configuration"
    "Packaged (UTC): $builtAt"
    "Target: Windows x64; requires Microsoft Edge or Google Chrome"
    "Unsigned build; verify the SHA-256 of the release ZIP before use."
) | Set-Content -LiteralPath (Join-Path $stage 'VERSION.txt') -Encoding ASCII

# 4. Archive
$zipName = "$stageName.zip"
$zip = Join-Path $outRoot $zipName
if (Test-Path -LiteralPath $zip) { Remove-Item -LiteralPath $zip -Force }
Compress-Archive -Path (Join-Path $stage '*') -DestinationPath $zip -CompressionLevel Optimal

# 5. Checksums
$hash = (Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash.ToLowerInvariant()
$sumLine = "$hash  $zipName"
Set-Content -LiteralPath (Join-Path $outRoot 'SHA256SUMS.txt') -Value $sumLine -Encoding ASCII

Write-Host ''
Write-Host "Packaged: $zip"
Write-Host "SHA-256:  $hash"
Write-Host "Staged:   $stage"
