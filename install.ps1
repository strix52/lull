# Installs Lull for the current user: copies lull.exe to %LOCALAPPDATA%\Programs\Lull
# and adds a Start menu shortcut, so Windows Search and launchers find it.
# Run from the unzipped folder:  powershell -ExecutionPolicy Bypass -File install.ps1
# Add -Autostart to also start Lull when you sign in. Add -Uninstall to remove it all.
param([switch]$Autostart, [switch]$Uninstall)
$ErrorActionPreference = 'Stop'

$dir = Join-Path $env:LOCALAPPDATA 'Programs\Lull'
$exe = Join-Path $dir 'lull.exe'
$lnk = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs\Lull.lnk'
$run = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'

if (Test-Path $exe) { & $exe --stop 2>$null | Out-Null }

if ($Uninstall) {
    Remove-ItemProperty $run -Name Lull -ErrorAction SilentlyContinue
    Remove-Item $lnk -ErrorAction SilentlyContinue
    Remove-Item $dir -Recurse -ErrorAction SilentlyContinue
    Write-Host "Lull removed. Settings stay in $env:APPDATA\Lull."
    return
}

$src = Join-Path $PSScriptRoot 'lull.exe'
if (-not (Test-Path $src)) { $src = Join-Path $PSScriptRoot 'app\target\release\lull.exe' }
New-Item -ItemType Directory -Force $dir | Out-Null
Copy-Item $src $exe -Force

$shell = New-Object -ComObject WScript.Shell
$s = $shell.CreateShortcut($lnk)
$s.TargetPath = $exe
$s.WorkingDirectory = $dir
$s.Description = 'Video wallpaper that pauses when hidden'
$s.IconLocation = "$exe,0"
$s.Save()

if ($Autostart) {
    New-ItemProperty $run -Name Lull -Value "`"$exe`"" -PropertyType String -Force | Out-Null
}

Start-Process $exe
Write-Host "Lull installed to $dir and added to the Start menu."
