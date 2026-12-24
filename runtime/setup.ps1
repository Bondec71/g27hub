#Requires -Version 5.1
# Re-applies the user-mode G27 FFB registration in HKCU only.
# No administrator rights are needed. Reversible with uninstall.ps1.
$ErrorActionPreference = 'Stop'

$here   = Split-Path -Parent $MyInvocation.MyCommand.Path
$cls    = '{8ACC65FB-83D9-44C6-B251-44A0CA4E2609}'
$oem    = 'HKCU:\System\CurrentControlSet\Control\MediaProperties\PrivateProperties\Joystick\OEM\VID_046D&PID_C29B'
$ffb    = Join-Path $oem 'OEMForceFeedback'
$dll64  = Join-Path $here 'g27ffb.dll'
$dll32  = Join-Path $here 'g27ffb32.dll'
$ctl    = Join-Path $here 'g27ctl.exe'
$backup = Join-Path $here 'backup'
New-Item -ItemType Directory -Force -Path $backup | Out-Null

foreach ($f in @($dll64, $dll32, $ctl)) {
    if (-not (Test-Path $f)) { throw "Missing file: $f" }
}

# --- backup current state -------------------------------------------------
$ts = Get-Date -Format 'yyyyMMdd-HHmmss'
& reg.exe export 'HKCU\System\CurrentControlSet\Control\MediaProperties\PrivateProperties\Joystick\OEM\VID_046D&PID_C29B' (Join-Path $backup "oem-$ts.reg") /y | Out-Null
if (Test-Path "HKCU:\Software\Classes\CLSID\$cls") {
    & reg.exe export "HKCU\Software\Classes\CLSID\$cls" (Join-Path $backup "clsid64-$ts.reg") /y | Out-Null
}
if (Test-Path "HKCU:\Software\Classes\WOW6432Node\CLSID\$cls") {
    & reg.exe export "HKCU\Software\Classes\WOW6432Node\CLSID\$cls" (Join-Path $backup "clsid32-$ts.reg") /y | Out-Null
}

function Set-BinValue([string]$Path, [string]$Name, [byte[]]$Bytes) {
    if (-not (Test-Path $Path)) { New-Item -Path $Path -Force | Out-Null }
    New-ItemProperty -Path $Path -Name $Name -Value $Bytes -PropertyType Binary -Force | Out-Null
}
function Set-StrValue([string]$Path, [string]$Name, [string]$Value) {
    if (-not (Test-Path $Path)) { New-Item -Path $Path -Force | Out-Null }
    if ($Name -eq '(default)') {
        New-ItemProperty -Path $Path -Name '(default)' -Value $Value -PropertyType String -Force | Out-Null
    } else {
        New-ItemProperty -Path $Path -Name $Name -Value $Value -PropertyType String -Force | Out-Null
    }
}

# --- device FF axes (DirectInput validates effect axes against these) -----
# Values copied from Logitech's original wmjoyhid.inf (G25/G27 section).
foreach ($n in 0, 1) {
    $ax = Join-Path $oem "Axes\$n"
    Set-BinValue $ax 'Attributes' ([byte[]]@(0x01, 0x81, 0x00, 0x00))
    Set-BinValue $ax 'FFAttributes' ([byte[]]@(0x0A, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00))
}

# --- OEMForceFeedback root (DIFFDEVICEATTRIBUTES, 12 bytes from INF) -------
Set-BinValue $ffb 'Attributes' ([byte[]]@(0x00, 0x00, 0x00, 0x00, 0xE8, 0x03, 0x00, 0x00, 0xE8, 0x03, 0x00, 0x00))
Set-StrValue $ffb 'CLSID' $cls

# --- effect descriptions: exact bytes from the same INF --------------------
# Attributes = DIEFFECTATTRIBUTES (20 bytes): dwEffectId, dwEffType,
#              dwStaticParams, dwDynamicParams, dwCoords.
$effects = @(
    @{ k = '20'; n = 'Constant Force'; b = @(0,0,0,0, 0x01,0x86,0,0, 0xED,3,0,0, 0xED,3,0,0, 0x30,0,0,0) },
    @{ k = '21'; n = 'Ramp Force';     b = @(1,0,0,0, 0x02,0x86,0,0, 0xEF,3,0,0, 0xEF,3,0,0, 0x30,0,0,0) },
    @{ k = '22'; n = 'Square';         b = @(2,0,0,0, 0x03,0x86,0,0, 0xEF,3,0,0, 0xEF,3,0,0, 0x30,0,0,0) },
    @{ k = '23'; n = 'Sine';           b = @(3,0,0,0, 0x03,0x86,0,0, 0xEF,3,0,0, 0xEF,3,0,0, 0x30,0,0,0) },
    @{ k = '24'; n = 'Triangle';       b = @(4,0,0,0, 0x03,0x86,0,0, 0xEF,3,0,0, 0xEF,3,0,0, 0x30,0,0,0) },
    @{ k = '25'; n = 'Sawtooth Up';    b = @(5,0,0,0, 0x03,0x86,0,0, 0xEF,3,0,0, 0xEF,3,0,0, 0x30,0,0,0) },
    @{ k = '26'; n = 'Sawtooth Down';  b = @(6,0,0,0, 0x03,0x86,0,0, 0xEF,3,0,0, 0xEF,3,0,0, 0x30,0,0,0) },
    @{ k = '27'; n = 'Spring';         b = @(7,0,0,0, 0x04,0xD8,0,0, 0x6D,3,0,0, 0x6D,3,0,0, 0x30,0,0,0) },
    @{ k = '28'; n = 'Damper';         b = @(8,0,0,0, 0x04,0xD8,0,0, 0x6D,3,0,0, 0x6D,3,0,0, 0x30,0,0,0) },
    @{ k = '29'; n = 'Inertia';        b = @(9,0,0,0, 0x04,0xD8,0,0, 0x6D,3,0,0, 0x6D,3,0,0, 0x30,0,0,0) },
    @{ k = '2A'; n = 'Friction';       b = @(0x0A,0,0,0, 0x04,0xD8,0,0, 0x6D,3,0,0, 0x6D,3,0,0, 0x30,0,0,0) }
)
foreach ($e in $effects) {
    $guid = '{13541C' + $e.k + '-8E33-11D0-9AD0-00A0C9A06E35}'
    $p = Join-Path (Join-Path $ffb 'Effects') $guid
    [byte[]]$bytes = $e.b
    Set-BinValue $p 'Attributes' $bytes
    Set-StrValue $p '(default)' $e.n
}

# --- COM in-proc servers (64-bit and 32-bit registry views) ----------------
$k64 = "HKCU:\Software\Classes\CLSID\$cls"
Set-StrValue $k64 '(default)' 'g27ffb DirectInput effect driver'
Set-StrValue (Join-Path $k64 'InProcServer32') '(default)' $dll64
Set-StrValue (Join-Path $k64 'InProcServer32') 'ThreadingModel' 'Both'

$k32 = "HKCU:\Software\Classes\WOW6432Node\CLSID\$cls"
Set-StrValue $k32 '(default)' 'g27ffb DirectInput effect driver (32-bit)'
Set-StrValue (Join-Path $k32 'InProcServer32') '(default)' $dll32
Set-StrValue (Join-Path $k32 'InProcServer32') 'ThreadingModel' 'Both'

# --- wheel to native 900 mode (no admin needed) -----------------------------
& $ctl log 0 | Out-Null
& $ctl native --range 900

# --- logon auto-start: hidden watcher keeps native mode across replugs ------
$startup = [Environment]::GetFolderPath('Startup')
$watch   = Join-Path $here 'watch.ps1'
$vbsPath = Join-Path $startup 'G27FFB-watch.vbs'
$vbs = @(
    'Set sh = CreateObject("WScript.Shell")',
    ('sh.Run "powershell.exe -NoProfile -WindowStyle Hidden -ExecutionPolicy Bypass -File ""' + $watch + '""", 0, False')
) -join "`r`n"
Set-Content -Path $vbsPath -Value $vbs -Encoding ASCII

$already = Get-CimInstance Win32_Process -Filter "Name='powershell.exe'" |
    Where-Object { $_.CommandLine -like "*$watch*" -and $_.CommandLine -notlike '*G27FFB*setup*' }
if ($already) {
    $already | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
    Start-Sleep -Milliseconds 400
}
Start-Process -FilePath 'powershell.exe' -WindowStyle Hidden -ArgumentList @(
    '-NoProfile', '-WindowStyle', 'Hidden', '-ExecutionPolicy', 'Bypass', '-File', $watch
)

Write-Host ''
Write-Host 'FFB registration complete. Contents of the installed files:'
Get-ChildItem $here | Select-Object Name, Length | Format-Table -AutoSize
