# Auto-keeps the G27 in native 900-degree mode.
# The wheel falls back to compatibility mode (PID_C294) after a power cycle or
# USB reconnect; this watcher switches it back automatically (PID_C29B).
$ErrorActionPreference = 'SilentlyContinue'
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$ctl  = Join-Path $here 'g27ctl.exe'
while ($true) {
    $out = (& $ctl status 2>$null) -join "`n"
    if ($LASTEXITCODE -eq 0 -and $out -match 'mode=compatibility') {
        & $ctl native --range 900 *> $null
    }
    Start-Sleep -Seconds 2
}
