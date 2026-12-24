#Requires -Version 5.1
<#
.SYNOPSIS
Build G27 Hub and optionally run the automated tests.

.DESCRIPTION
Requires a Rust stable toolchain on PATH (cargo).
The embedded web UI is compiled into the executable; no Node.js/npm is needed.

.PARAMETER Test
Run `cargo test --release --locked` before building.
#>
[CmdletBinding()]
param(
    [switch]$Test
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $MyInvocation.MyCommand.Path

if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    throw 'cargo not found. Install Rust stable from https://rustup.rs and reopen the terminal.'
}

Push-Location $root
try {
    if ($Test) {
        Write-Host 'Running tests...'
        & cargo test --release --locked
        if ($LASTEXITCODE -ne 0) { throw "cargo test failed with exit code $LASTEXITCODE" }
    }

    Write-Host 'Building G27 Hub (release)...'
    & cargo build --release --locked
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed with exit code $LASTEXITCODE" }

    $exe = Join-Path $root 'target\release\g27hub.exe'
    if (-not (Test-Path $exe)) { throw "Build finished but $exe was not found." }
    Write-Host "Built: $exe"
}
finally {
    Pop-Location
}
