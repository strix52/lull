param(
    [int]$Rounds=2,
    [int]$Seconds=120,
    [int]$Settle=15,
    [string]$Label='Power1',
    [string[]]$Conditions=@('Static','FeatherWall','Frame','Engine')
)
# Interleaved power and presentation run. Each condition shows the desktop for $Seconds
# after a $Settle warm-up. Samples RAPL package power, battery discharge and app CPU once a second.
# Frame timing comes from a separate elevated PresentMon capture (see power-presentmon.ps1).
$ErrorActionPreference='Stop'
$Conditions=@($Conditions | ForEach-Object { $_ -split ',' } | Where-Object { $_ })
Add-Type @'
using System; using System.Text; using System.Runtime.InteropServices;
public static class PowerWin {
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetClassName(IntPtr h, StringBuilder s,int n);
  public static string Foreground(){ var s=new StringBuilder(256); GetClassName(GetForegroundWindow(),s,256); return s.ToString(); }
}
'@
$root=$PSScriptRoot
$feather=Join-Path $root 'FeatherWall/featherwall.exe'
$proto=Join-Path $root 'Prototype/wallpaper-prototype.exe'
$media=Join-Path $root 'test-1080p30.mp4'
$featherConfig=Join-Path $env:APPDATA 'FeatherWall/config.json'
$samplesPath=Join-Path $root "$Label-samples.csv"
$markersPath=Join-Path $root "$Label-markers.csv"
$progress=Join-Path $root "$Label-progress.txt"
$shell=New-Object -ComObject Shell.Application
$counters='\Energy Meter(RAPL_Package0_PKG)\Power','\Energy Meter(RAPL_Package0_PP0)\Power','\Energy Meter(RAPL_Package0_PP1)\Power'
function Note([string]$m){ "$(Get-Date -Format HH:mm:ss) $m" | Add-Content -LiteralPath $progress }
function EngineProcs { @(Get-Process featherwall,wallpaper-prototype -ErrorAction SilentlyContinue) }

function Start-Condition([string]$c){
    switch($c){
        'Static' { return }
        'FeatherWall' {
            if(Test-Path -LiteralPath $featherConfig){ throw 'FeatherWall config already exists' }
            New-Item -ItemType Directory -Path (Split-Path $featherConfig) -Force | Out-Null
            @{fit='Fill'; volume=0; muteVideo=$true; runAtStartup=$false; wallpapers=@(@{monitor='*';path=$media}); clock=@{enabled=$false};info=@{enabled=$false};pause=@{onFullscreen=$true;onBatterySaver=$false;onRemoteSession=$true};widgets=@{themesNoticeShown=$true}} |
                ConvertTo-Json -Depth 5 | Set-Content -LiteralPath $featherConfig
            Start-Process -FilePath $feather -ArgumentList '--no-shortcut' -WindowStyle Hidden | Out-Null
        }
        'Frame'  { Start-Process -FilePath $proto -ArgumentList "--frame-server `"$media`"" -WindowStyle Hidden -RedirectStandardError (Join-Path $root "$Label-frame.log") | Out-Null }
        'Engine' { Start-Process -FilePath $proto -ArgumentList "`"$media`"" -WindowStyle Hidden -RedirectStandardError (Join-Path $root "$Label-engine.log") | Out-Null }
    }
}
function Stop-Condition([string]$c){
    if($c -eq 'FeatherWall'){ $p=Start-Process $feather '--exit' -WindowStyle Hidden -PassThru; [void]$p.WaitForExit(5000) }
    if($c -in 'Frame','Engine'){ $p=Start-Process $proto '--stop' -WindowStyle Hidden -PassThru; [void]$p.WaitForExit(5000) }
    $deadline=(Get-Date).AddSeconds(8)
    while(@(EngineProcs).Count -and (Get-Date) -lt $deadline){ Start-Sleep -Milliseconds 250 }
    EngineProcs | Stop-Process -Force -ErrorAction SilentlyContinue
    if($c -eq 'FeatherWall' -and (Test-Path -LiteralPath $featherConfig)){ Remove-Item -LiteralPath $featherConfig -Force }
}

if(@(EngineProcs).Count){ throw 'A wallpaper engine is already running' }
"Condition,Round,Time,PkgMw,Pp0Mw,Pp1Mw,DischargeMw,PowerOnline,AppCpuPct,Foreground" | Set-Content -LiteralPath $samplesPath
"Condition,Round,Start,End" | Set-Content -LiteralPath $markersPath
$order=@()
for($r=1;$r -le $Rounds;$r++){
    $set=if($r % 2){$Conditions}else{$Conditions[($Conditions.Count-1)..0]}
    foreach($c in $set){ $order+=[pscustomobject]@{Condition=$c;Round=$r} }
}
Note "Starting; order $($order.Condition -join ',')"
try {
    foreach($step in $order){
        $c=$step.Condition
        Start-Condition $c
        $shell.MinimizeAll()
        Start-Sleep -Seconds $Settle
        if($c -ne 'Static' -and -not @(EngineProcs).Count){ throw "$c exited during warm-up" }
        $start=Get-Date
        $procs=EngineProcs
        $lastCpu=($procs | Measure-Object CPU -Sum).Sum; $lastT=[Diagnostics.Stopwatch]::StartNew()
        while(((Get-Date)-$start).TotalSeconds -lt $Seconds){
            $tick=[Diagnostics.Stopwatch]::StartNew()
            $s=(Get-Counter $counters -ErrorAction SilentlyContinue).CounterSamples
            $v=@{}; foreach($x in $s){ if($x.Status -in 0,1){ $v[$x.InstanceName]=[math]::Round($x.CookedValue,0) } }
            $b=Get-CimInstance -Namespace root\wmi -ClassName BatteryStatus | Select-Object -First 1
            foreach($p in $procs){ $p.Refresh() }
            $cpu=($procs | Measure-Object CPU -Sum).Sum
            $appPct=if($procs.Count){[math]::Round(100*($cpu-$lastCpu)/$lastT.Elapsed.TotalSeconds,2)}else{0}
            $lastCpu=$cpu; $lastT.Restart()
            "$c,$($step.Round),$((Get-Date).ToString('o')),$($v['rapl_package0_pkg']),$($v['rapl_package0_pp0']),$($v['rapl_package0_pp1']),$($b.DischargeRate),$($b.PowerOnline),$appPct,$([PowerWin]::Foreground())" | Add-Content -LiteralPath $samplesPath
            $wait=1000-$tick.ElapsedMilliseconds; if($wait -gt 0){ Start-Sleep -Milliseconds $wait }
        }
        "$c,$($step.Round),$($start.ToString('o')),$((Get-Date).ToString('o'))" | Add-Content -LiteralPath $markersPath
        Note "$c round $($step.Round) done"
        Stop-Condition $c
        Start-Sleep -Seconds 3
    }
} finally {
    if(Get-Process featherwall -ErrorAction SilentlyContinue){ Stop-Condition 'FeatherWall' }
    if(Get-Process wallpaper-prototype -ErrorAction SilentlyContinue){ Stop-Condition 'Frame' }
    if(Test-Path -LiteralPath $featherConfig){ Remove-Item -LiteralPath $featherConfig -Force }
    $shell.UndoMinimizeALL()
    Note 'Finished'
}
