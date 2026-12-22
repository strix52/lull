# Installs Lull for the current user: copies lull.exe and lull-settings.exe
# to %LOCALAPPDATA%\Programs\Lull
# and adds a Start menu shortcut, so Windows Search and launchers find it.
# Run from the unzipped folder:  powershell -ExecutionPolicy Bypass -File install.ps1
# Add -Autostart to also start Lull when you sign in. Add -Uninstall to remove it all.
param([switch]$Autostart, [switch]$Uninstall)
$ErrorActionPreference = 'Stop'

$dir = Join-Path $env:LOCALAPPDATA 'Programs\Lull'
$exe = Join-Path $dir 'lull.exe'
$lnk = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs\Lull.lnk'
$run = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'

# Stop only the installed copies. The settings window has no unsaved state.
Get-Process lull-settings -ErrorAction SilentlyContinue |
    Where-Object { $_.Path -eq (Join-Path $dir 'lull-settings.exe') } |
    ForEach-Object { Stop-Process -Id $_.Id -Force; [void]$_.WaitForExit(5000) }
# Not `& $exe`: PowerShell 5 stops on the "not running" message of lull.exe.
if (Test-Path $exe) { Start-Process $exe -ArgumentList '--stop' -Wait -WindowStyle Hidden }

if ($Uninstall) {
    Remove-ItemProperty $run -Name Lull -ErrorAction SilentlyContinue
    Remove-Item $lnk -ErrorAction SilentlyContinue
    Remove-Item $dir -Recurse -ErrorAction SilentlyContinue
    Write-Host "Lull removed. Settings stay in $env:APPDATA\Lull."
    return
}

New-Item -ItemType Directory -Force $dir | Out-Null
foreach ($file in @(
        @{ Name = 'lull.exe'; Built = 'app\target\release' },
        @{ Name = 'lull-settings.exe'; Built = 'settings\target\release' })) {
    $src = Join-Path $PSScriptRoot $file.Name
    if (-not (Test-Path $src)) { $src = Join-Path (Join-Path $PSScriptRoot $file.Built) $file.Name }
    Copy-Item $src (Join-Path $dir $file.Name) -Force
}
$notices = Join-Path $PSScriptRoot 'THIRD-PARTY-NOTICES.md'
if (Test-Path $notices) { Copy-Item $notices $dir -Force }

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
