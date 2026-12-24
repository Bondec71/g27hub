# Removes the user-mode G27 FFB registration and the auto-start watcher.
# Only touches the keys created by setup.ps1. No admin rights are needed.
$ErrorActionPreference = 'SilentlyContinue'
$here   = Split-Path -Parent $MyInvocation.MyCommand.Path
$cls    = '{8ACC65FB-83D9-44C6-B251-44A0CA4E2609}'
$oem    = 'HKCU:\System\CurrentControlSet\Control\MediaProperties\PrivateProperties\Joystick\OEM\VID_046D&PID_C29B'

# stop the watcher started by the Startup shortcut / by hand
Get-CimInstance Win32_Process -Filter "Name='powershell.exe'" |
    Where-Object { $_.CommandLine -like "*$here*watch.ps1*" } |
    ForEach-Object { Stop-Process -Id $_.ProcessId -Force }

# remove the Startup shortcut script
$startup = [Environment]::GetFolderPath('Startup')
$vbs = Join-Path $startup 'G27FFB-watch.vbs'
if (Test-Path $vbs) { Remove-Item $vbs -Force }

# remove our COM registrations (both registry views)
Remove-Item -Path "HKCU:\Software\Classes\CLSID\$cls" -Recurse -Force
Remove-Item -Path "HKCU:\Software\Classes\WOW6432Node\CLSID\$cls" -Recurse -Force

# remove the OEM feedback description and FF axes we created
Remove-Item -Path (Join-Path $oem 'OEMForceFeedback') -Recurse -Force
Remove-Item -Path (Join-Path $oem 'Axes') -Recurse -Force

# remove driver configuration
Remove-Item -Path 'HKCU:\Software\g27tool' -Recurse -Force

Write-Host 'G27FFB registration and auto-start removed. Reboot or replug the wheel to return it to compatibility mode.'
