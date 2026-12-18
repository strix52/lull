param([string]$Csv,[string]$Markers,[double]$OffsetHours=0)
# PresentMon 2.6.1 --date_time wrote local time shifted by +5:30 on this PC (IST); pass -OffsetHours 5.5.
# Summarize PresentMon v2 output per benchmark window from power.ps1 markers.
$ErrorActionPreference='Stop'
$rows=Import-Csv -LiteralPath $Csv
$cols=$rows[0].PSObject.Properties.Name
$timeCol=$cols | Where-Object { $_ -match 'DateTime' } | Select-Object -First 1
$frameCol=@('FrameTime','MsBetweenPresents') | Where-Object { $_ -in $cols } | Select-Object -First 1
$shownCol=@('DisplayedTime','MsBetweenDisplayChange') | Where-Object { $_ -in $cols } | Select-Object -First 1
"Columns used: time=$timeCol frame=$frameCol displayed=$shownCol"
function Pct($v,[double]$p){ if(-not $v.Count){return $null}; $s=@($v|Sort-Object); $s[[math]::Min($s.Count-1,[int][math]::Floor($p*$s.Count))] }
$marks=Import-Csv -LiteralPath $Markers | Where-Object Condition -ne 'Static'
foreach($m in $marks){
    $a=[datetime]::Parse($m.Start).AddHours($OffsetHours); $b=[datetime]::Parse($m.End).AddHours($OffsetHours)
    $w=@($rows | Where-Object { $t=[datetime]::Parse($_.$timeCol); $t -ge $a -and $t -le $b })
    foreach($g in ($w | Group-Object Application,SwapChainAddress)){
        $f=@($g.Group | ForEach-Object { $x=$_.$frameCol; if($x -and $x -ne 'NA'){[double]$x} })
        $d=@($g.Group | ForEach-Object { $x=$_.$shownCol; if($x -and $x -ne 'NA'){[double]$x} })
        $dropped=@($g.Group | Where-Object { $_.$shownCol -eq 'NA' -or [string]::IsNullOrEmpty($_.$shownCol) }).Count
        [pscustomobject]@{
            Condition=$m.Condition; Round=$m.Round; Swapchain=$g.Name; Presents=$g.Count
            PresentFps=[math]::Round($g.Count/($b-$a).TotalSeconds,2)
            FrameP50=[math]::Round((Pct $f 0.5),2); FrameP99=[math]::Round((Pct $f 0.99),2); FrameMax=[math]::Round(($f|Measure-Object -Maximum).Maximum,2)
            ShownP50=[math]::Round((Pct $d 0.5),2); ShownP99=[math]::Round((Pct $d 0.99),2)
            Over50ms=@($d | Where-Object { $_ -gt 50 }).Count
            DroppedPct=[math]::Round(100*$dropped/[math]::Max(1,$g.Count),2)
            Mode=($g.Group | Group-Object PresentMode | Sort-Object Count -Descending | Select-Object -First 1).Name
        }
    }
}
