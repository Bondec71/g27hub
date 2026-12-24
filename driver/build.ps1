#requires -Version 7
param(
    [ValidateSet('g27ctl', 'g27ffb', 'fftest', 'all')]
    [string]$Target = 'all'
)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

$root = $PSScriptRoot
$tools = "$root\tools"

$zigVer = '0.16.0'
$zigUrl = "https://ziglang.org/download/0.16.0/zig-x86_64-windows-0.16.0.zip"
$zigSha = '68659eb5f1e4eb1437a722f1dd889c5a322c9954607f5edcf337bc3684a75a7e'

$env:ZIG_GLOBAL_CACHE_DIR = "$tools\zig-cache-global"
$env:ZIG_LOCAL_CACHE_DIR = "$tools\zig-cache-local"

$existing = Get-ChildItem $tools -Recurse -Filter zig.exe -ErrorAction SilentlyContinue | Select-Object -First 1
if (-not $existing) {
    New-Item -ItemType Directory -Force -Path $tools | Out-Null
    $zipPath = "$tools\zig-$zigVer.zip"
    Write-Host "Downloading Zig $zigVer from $zigUrl..."
    Invoke-WebRequest -Uri $zigUrl -OutFile $zipPath

    $actualSha = (Get-FileHash -Algorithm SHA256 -Path $zipPath).Hash
    if ($actualSha.ToLower() -ne $zigSha.ToLower()) {
        Remove-Item -Force $zipPath
        throw "Zig SHA256 mismatch: expected $zigSha, got $actualSha"
    }

    Write-Host "Extracting Zig into $tools..."
    Expand-Archive -Path $zipPath -DestinationPath $tools -Force
    Remove-Item -Force $zipPath
}

$zig = (Get-ChildItem $tools -Recurse -Filter zig.exe | Select-Object -First 1).FullName
if (-not $zig) {
    throw "zig.exe not found under $tools after extraction"
}

$binDir = "$root\bin"
New-Item -ItemType Directory -Force -Path $binDir | Out-Null

$commonArgs = @('cc', '-target', 'x86_64-windows-gnu', '-O2', '-Wall', '-Wextra', "-I$root\src\common")

function Build-Target {
    param(
        [string]$Name,
        [string[]]$CcArgs
    )
    Write-Host "Building $Name..."
    & $zig @CcArgs
    if ($LASTEXITCODE) { throw "Build of $Name failed (exit $LASTEXITCODE)" }
}

if ($Target -eq 'g27ctl' -or $Target -eq 'all') {
    $srcs = @(
        "$root\src\g27ctl\main.c"
    )
    if (Test-Path "$root\src\g27ctl\g27reg.c") { $srcs += "$root\src\g27ctl\g27reg.c" }
    if (Test-Path "$root\src\common\g27hid.c") { $srcs += "$root\src\common\g27hid.c" }
    if (Test-Path "$root\src\common\g27cfg.c") { $srcs += "$root\src\common\g27cfg.c" }

    $ccArgs = $commonArgs + $srcs + @('-o', "$binDir\g27ctl.exe", '-lhid', '-lsetupapi', '-ladvapi32', '-lshell32')
    Build-Target -Name 'g27ctl.exe' -CcArgs $ccArgs
}

if ($Target -eq 'g27ffb' -or $Target -eq 'all') {
    if (Test-Path "$root\src\g27ffb\g27ffb.c") {
        $srcs = @(
            "$root\src\g27ffb\g27ffb.c"
        )
        if (Test-Path "$root\src\g27ffb\effects.c") { $srcs += "$root\src\g27ffb\effects.c" }
        if (Test-Path "$root\src\common\g27hid.c") { $srcs += "$root\src\common\g27hid.c" }
        if (Test-Path "$root\src\common\g27cfg.c") { $srcs += "$root\src\common\g27cfg.c" }
        if (Test-Path "$root\src\common\g27log.c") { $srcs += "$root\src\common\g27log.c" }

        $defFile = "$root\src\g27ffb\g27ffb.def"
        $extra = @()
        if (Test-Path $defFile) { $extra += $defFile }

        $ccArgs = $commonArgs + @('-shared') + $srcs + $extra + @('-o', "$binDir\g27ffb.dll", '-lhid', '-lsetupapi', '-ladvapi32')
        Build-Target -Name 'g27ffb.dll' -CcArgs $ccArgs
    } elseif ($Target -eq 'g27ffb') {
        throw "src\g27ffb\g27ffb.c does not exist yet"
    }
}

if ($Target -eq 'fftest' -or $Target -eq 'all') {
    if (Test-Path "$root\tests\fftest.c") {
        $ccArgs = $commonArgs + @("$root\tests\fftest.c", '-o', "$binDir\fftest.exe", '-ldinput8', '-lole32', '-luser32')
        Build-Target -Name 'fftest.exe' -CcArgs $ccArgs
    } elseif ($Target -eq 'fftest') {
        throw "tests\fftest.c does not exist yet"
    }
}

Write-Host "Build complete."
