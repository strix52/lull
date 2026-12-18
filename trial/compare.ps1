param(
    [ValidateSet('Windows','FeatherWall','Lively','Prototype')][string]$App,
    [string]$Pass='',
    [switch]$CoverOnly,
    [switch]$ReleaseProbe,
    [switch]$FrameServer
)
$ErrorActionPreference='Stop'
Add-Type @'
using System;
using System.Text;
using System.Runtime.InteropServices;
public static class TrialWin {
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetClassName(IntPtr h, StringBuilder s,int n);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h,out uint p);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h,out Rect r);
  [DllImport("user32.dll")] public static extern bool ShowWindowAsync(IntPtr h,int command);
  [StructLayout(LayoutKind.Sequential)] public struct Rect { public int Left, Top, Right, Bottom; }
  public static string ForegroundRect() {
    Rect r; GetWindowRect(GetForegroundWindow(),out r);
    return r.Left+","+r.Top+","+r.Right+","+r.Bottom;
  }
  public static string Foreground() {
    var h=GetForegroundWindow(); var s=new StringBuilder(256); uint p;
    GetClassName(h,s,256); GetWindowThreadProcessId(h,out p);
    return s.ToString()+":"+p;
  }
}
'@
$root=$PSScriptRoot
$exe=Join-Path $root 'FeatherWall/featherwall.exe'
$lively=Join-Path $root 'Lively/Lively.exe'
$prototype=Join-Path $root 'Prototype/wallpaper-prototype.exe'
$media=Join-Path $root 'test-1080p30.mp4'
$featherConfig=Join-Path $env:APPDATA 'FeatherWall/config.json'
$log=Join-Path $env:LOCALAPPDATA 'FeatherWall/featherwall.log'
$shell=New-Object -ComObject Shell.Application
$cover=$null
$main=$null
$createdConfig=$false
$minimized=$false
$label="$App$Pass"
$trialLog=Join-Path $root "$label-progress.txt"
function Note([string]$Message) { "$(Get-Date -Format HH:mm:ss) $Message" | Add-Content -LiteralPath $trialLog }
function Invoke-Lively([string]$Arguments) {
    $proc=Start-Process -FilePath $lively -ArgumentList $Arguments -WindowStyle Hidden -PassThru
    if(-not $proc.WaitForExit(8000)){ throw "Lively command did not return: $Arguments" }
}
function EngineProcesses {
    @(Get-Process | Where-Object { $_.Path -and $_.Path.StartsWith("$root\$App\",[StringComparison]::OrdinalIgnoreCase) })
}
function Stop-Command([string]$Path,[string]$Arguments) {
    $command=Start-Process -FilePath $Path -ArgumentList $Arguments -WindowStyle Hidden -PassThru
    if(-not $command.WaitForExit(5000)){
        Stop-Process -Id $command.Id -ErrorAction SilentlyContinue
        Note "Stop command timed out: $Path"
    }
}
function Sample([string]$Phase,[int]$Count) {
    $rows=@()
    $watch=[Diagnostics.Stopwatch]::StartNew()
    $initial=EngineProcesses
    $cpu=($initial | Measure-Object CPU -Sum).Sum
    $dwm=Get-Process dwm | Where-Object SessionId -eq (Get-Process -Id $PID).SessionId
    $dwmStart=$dwm.CPU
    $paths=@('\GPU Engine(*)\Utilization Percentage','\GPU Process Memory(*)\Dedicated Usage','\GPU Process Memory(*)\Shared Usage','\Process(dwm*)\% Processor Time')
    if($Count -eq 0){$Count=4}
    for($i=0;$i -lt $count;$i++){
        $engine=EngineProcesses
        $pattern='^pid_('+(($engine.Id | ForEach-Object { [string]$_ }) -join '|')+')_'
        # Windows can invalidate one wildcard instance while the query is being sampled.
        # Keep the valid counters and keep missing measurements distinct from zero activity.
        $counters=@((Get-Counter $paths -ErrorAction SilentlyContinue).CounterSamples |
            Where-Object { $_ -and $_.Status -in 0,1 })
        $gpu=@($counters | Where-Object { $_.InstanceName -match $pattern })
        $decode=@($gpu | Where-Object InstanceName -Match 'engtype_VideoDecode$')
        $gpuMemoryAvailable=@($counters | Where-Object Path -Like '*\gpu process memory(*)\shared usage').Count -gt 0
        $dwmCounters=@($counters | Where-Object Path -Match '\\process\(dwm[^)]*\)\\% processor time$')
        $engine=EngineProcesses
        $rows+= [pscustomobject]@{
            Foreground=[TrialWin]::Foreground()
            ForegroundRect=[TrialWin]::ForegroundRect()
            PrivateMiB=[math]::Round((($engine | Measure-Object PrivateMemorySize64 -Sum).Sum / 1MB),1)
            WorkingMiB=[math]::Round((($engine | Measure-Object WorkingSet64 -Sum).Sum / 1MB),1)
            DecodePeak=($decode | Measure-Object CookedValue -Maximum).Maximum
            DecodeAdapters=@($decode | Where-Object CookedValue -gt 0 | ForEach-Object {
                if($_.InstanceName -match 'luid_([^_]+_[^_]+)'){ $Matches[1] }
            } | Select-Object -Unique)
            Gpu3DPeak=($gpu | Where-Object InstanceName -Match 'engtype_3D$' | Measure-Object CookedValue -Maximum).Maximum
            DwmCpuCounter=if($dwmCounters.Count){($dwmCounters | Measure-Object CookedValue -Sum).Sum}else{$null}
            DedicatedMiB=if($gpuMemoryAvailable){[math]::Round((($gpu | Where-Object Path -Like '*\dedicated usage' | Measure-Object CookedValue -Sum).Sum / 1MB),1)}else{$null}
            SharedMiB=if($gpuMemoryAvailable){[math]::Round((($gpu | Where-Object Path -Like '*\shared usage' | Measure-Object CookedValue -Sum).Sum / 1MB),1)}else{$null}
        }
        Start-Sleep -Milliseconds 900
    }
    $final=EngineProcesses
    $cpuEnd=($final | Measure-Object CPU -Sum).Sum
    $dwm.Refresh()
    [pscustomobject]@{
        App=$App; Phase=$Phase; Seconds=$watch.Elapsed.TotalSeconds
        Processes=@($final | Select-Object ProcessName,Id)
        StablePids=(($initial.Id -join ',') -eq ($final.Id -join ','))
        AppCpuOneCorePct=100*($cpuEnd-$cpu)/$watch.Elapsed.TotalSeconds
        DwmCpuOneCorePct=if($null -ne $dwmStart -and $null -ne $dwm.CPU){100*($dwm.CPU-$dwmStart)/$watch.Elapsed.TotalSeconds}else{$null}
        Rows=$rows
    } | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath (Join-Path $root "$label-$Phase.json")
    Note "$Phase foreground: $($rows.Foreground -join ', ')"
    if($ReleaseProbe -and $Phase -in 'covered','long-cover' -and
        @($rows | Where-Object {$_.Foreground -notmatch ":$($cover.Id)$"}).Count){
        throw "Cover lost foreground during $Phase; $label-$Phase.json is diagnostic only"
    }
}
function Capture([string]$Phase) {
    $fg=[TrialWin]::Foreground()
    if($fg -ne ':0' -and $fg -notmatch '^(Progman|WorkerW|SHELLDLL_DefView|Shell_TrayWnd|HwndWrapper\[Lively;;[^]]+\]):'){ Note "Capture skipped, foreground $fg"; return }
    $path=Join-Path $root "$label-$Phase-%02d.png"
    & ffmpeg -hide_banner -loglevel error -y -f lavfi -i 'ddagrab=framerate=2,hwdownload,format=bgra' -frames:v 2 -vf 'crop=1440:810,scale=720:-1' $path
    if($LASTEXITCODE -ne 0){ Note "Desktop Duplication capture failed: $LASTEXITCODE" }
}
try {
    Note 'Starting'
    if(@(EngineProcesses).Count){throw "An instance of $App is already running"}
    if($App -eq 'FeatherWall'){
        if(Test-Path -LiteralPath $featherConfig){ throw 'FeatherWall config already exists' }
        New-Item -ItemType Directory -Path (Split-Path $featherConfig) -Force | Out-Null
        @{fit='Fill'; volume=0; muteVideo=$true; runAtStartup=$false; wallpapers=@(@{monitor='*';path=$media}); clock=@{enabled=$false};info=@{enabled=$false};pause=@{onFullscreen=$true;onBatterySaver=$true;onRemoteSession=$true};widgets=@{themesNoticeShown=$true}} |
            ConvertTo-Json -Depth 5 | Set-Content -LiteralPath $featherConfig
        $createdConfig=$true
        $main=Start-Process -FilePath $exe -ArgumentList '--no-shortcut' -WindowStyle Hidden -PassThru
    }
    if($App -eq 'Lively'){
        $main=Start-Process -FilePath $lively -WindowStyle Hidden -PassThru
        Start-Sleep -Seconds 7
        Invoke-Lively 'closewp --monitor -1'
        Invoke-Lively "setwp --file `"$media`""
        Start-Sleep -Seconds 4
        Invoke-Lively 'app --showApp false --volume 0'
    }
    if($App -eq 'Prototype'){
        $prototypeArgs=if($FrameServer){'--frame-server "'+$media+'"'}else{'"'+$media+'"'}
        $main=Start-Process -FilePath $prototype -ArgumentList $prototypeArgs -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $root "$label-engine.log")
        if($main.HasExited){throw "Prototype exited with $($main.ExitCode); see $label-engine.log"}
    }
    $shell.MinimizeAll()
    $minimized=$true
    if($App -eq 'Lively' -and [TrialWin]::Foreground() -match ":$($main.Id)$"){
        [void][TrialWin]::ShowWindowAsync([TrialWin]::GetForegroundWindow(),6)
    }
    Start-Sleep -Seconds 6
    if(-not $CoverOnly){
        Capture 'visible'
        if($ReleaseProbe){Start-Sleep -Seconds 2}
        Sample 'visible'
    }
    $coverScript=Join-Path $root 'cover.ps1'
    $coverDuration=if($ReleaseProbe){90}else{45}
    $coverStart=[Diagnostics.Stopwatch]::StartNew()
    $cover=Start-Process -FilePath (Get-Process -Id $PID).Path -ArgumentList "-NoProfile -STA -File `"$coverScript`" -Seconds $coverDuration" -WindowStyle Hidden -PassThru
    Start-Sleep -Seconds 4
    if([TrialWin]::Foreground() -notmatch ":$($cover.Id)$"){
        Note "Cover did not take focus: $([TrialWin]::Foreground())"
        if($ReleaseProbe){throw 'Cover did not take focus'}
    }
    if($ReleaseProbe){
        Sample 'covered' 2
        $remaining=25-$coverStart.Elapsed.TotalSeconds
        if($remaining -gt 0){Start-Sleep -Milliseconds ([int]($remaining*1000))}
        Sample 'long-cover' 4
    } else {
        Sample 'covered'
    }
    Stop-Process -Id $cover.Id -ErrorAction SilentlyContinue
    $cover=$null
    Start-Sleep -Seconds 3
    Capture 'resumed'
    if($ReleaseProbe){Sample 'resumed' 2}
    if($App -eq 'FeatherWall' -and (Test-Path -LiteralPath $log)){ Copy-Item -LiteralPath $log -Destination (Join-Path $root "$label.log") }
} finally {
    if($cover -and -not $cover.HasExited){ Stop-Process -Id $cover.Id -ErrorAction SilentlyContinue }
    if($App -eq 'FeatherWall' -and $main -and -not $main.HasExited){
        try { Stop-Command $exe '--exit' } catch { Note $_ }
        [void]$main.WaitForExit(5000)
    }
    if($App -eq 'Lively' -and $main -and -not $main.HasExited){
        try { Invoke-Lively 'app --shutdown true'; [void]$main.WaitForExit(5000) } catch { Note $_ }
    }
    if($App -eq 'Prototype' -and $main -and -not $main.HasExited){
        try { Stop-Command $prototype '--stop' } catch { Note $_ }
        [void]$main.WaitForExit(5000)
    }
    if($main -and -not $main.HasExited){ Note 'Graceful exit did not complete'; Stop-Process -Id $main.Id -ErrorAction SilentlyContinue }
    if($createdConfig){ Remove-Item -LiteralPath $featherConfig -Force }
    if($minimized){ $shell.UndoMinimizeALL() }
    Note 'Finished'
}
