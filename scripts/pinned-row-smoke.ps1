$ErrorActionPreference='Stop'
if($env:RUSTGIT_ISOLATED_DESKTOP -ne '1'){
    & (Join-Path $PSScriptRoot 'native-desktop.ps1') -TestScript $PSCommandPath -OutputPath 'artifacts/pinned-row-native.log'
    if($LASTEXITCODE -ne 0){throw 'The native pinned tab row test failed.'}
    return
}

$taskRoot=Split-Path -Parent $PSScriptRoot
$taskRepo=Join-Path $taskRoot ('.references/pinned-row-'+[guid]::NewGuid().ToString('N'))
$taskData=$taskRepo+'-app-data'
$taskArtifacts=Join-Path $taskRoot 'artifacts/pinned-row-smoke'
[IO.Directory]::CreateDirectory($taskArtifacts)|Out-Null
$taskResult=Join-Path $taskArtifacts 'result.json'
$settings=Join-Path $taskData 'editor-tabs.json'
& python (Join-Path $PSScriptRoot 'create-fixture.py') $taskRepo
if($LASTEXITCODE -ne 0){throw 'Cannot create the pinned tab row fixture.'}
$longNames=@(1..5|ForEach-Object{"long_document_${_}_with_a_name_that_fills_the_editor_tab_strip.txt"})
foreach($name in $longNames){[IO.File]::WriteAllText((Join-Path $taskRepo $name),"long tab`n")}
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')

function Area([string]$Pattern){
    $found=[regex]::Matches((Read-RejectedLog),$Pattern+' x=([\d.-]+) y=([\d.-]+) width=([\d.]+) height=([\d.]+)')
    if($found.Count){return [int[]]@(1..4|ForEach-Object{[math]::Round([double]$found[-1].Groups[$_].Value)})}
    return $null
}
function Tab([int]$Id){ Area "EDITOR_TAB id=$Id" }
function Detached([int]$Id){ Area "EDITOR_GROUP_TAB group=1 id=$Id" }
function Select-Project([string]$Path,[int]$Inset,[switch]$Double){
    $pattern='PROJECT_ROW index=\d+ path='+[regex]::Escape(($Path|ConvertTo-Json -Compress))+' directory=(?:true|false) expanded=(?:true|false)'
    Wait-Rejected {$null -ne (Area $pattern)}
    $row=Area $pattern
    [PushSmokeInput]::Click($taskMain,($row[0]+$Inset),($row[1]+12))
    if($Double){Start-Sleep -Milliseconds 72;[PushSmokeInput]::Click($taskMain,($row[0]+$Inset),($row[1]+12))}
    Start-Sleep -Milliseconds 140
}
function Invoke-TabMenu([IntPtr]$Window,[int[]]$Area,[int]$Up){
    [PushSmokeInput]::RightClick($Window,($Area[0]+26),($Area[1]+12))
    Start-Sleep -Milliseconds 130
    $keys=@(35)
    for($i=0;$i -lt $Up;$i++){$keys+=38}
    [PushSmokeInput]::Keys($Window,[int[]]@($keys+13))
}
function Show-Settings {
    Invoke-TabMenu $taskMain (Tab 0) 0
    Wait-Rejected {(Find-Rejected 'Settings') -ne [IntPtr]::Zero}
    return (Find-Rejected 'Settings')
}
function Pin([int]$Id){
    Invoke-TabMenu $taskMain (Tab $Id) 2
    Wait-Rejected {(Read-RejectedLog).Contains("TAB_MENU action=Pin target=Editor($Id)")}
}

try {
    Start-Rejected 'pinned-row' -FileLog
    [PushSmokeInput]::Click($taskMain,19,103)
    Select-Project 'README.md' 78 -Double
    Select-Project 'src' 40
    Select-Project "src$([IO.Path]::DirectorySeparatorChar)main.rs" 90 -Double
    Select-Project 'notes.txt' 78 -Double
    Wait-Rejected {$null -ne (Tab 3)}
    Pin 2
    Pin 3
    $dialog=Show-Settings
    [PushSmokeInput]::Click($dialog,116,175)
    [PushSmokeInput]::Keys($dialog,[int[]]@(13))
    Wait-Rejected {(Find-Rejected 'Settings') -eq [IntPtr]::Zero -and (Tab 1)[1] -gt ((Tab 2)[1]+30) -and (Tab 2)[1] -eq (Tab 3)[1]}
    if(-not (Get-Content -Raw -LiteralPath $settings|ConvertFrom-Json).pinned_row){throw 'The pinned row preference was not saved.'}
    $shortPreferred=(Tab 2)[2]
    Capture-Rejected '01-top-pins.png' $taskMain

    $moving=Tab 3
    $regular=Tab 1
    [PushSmokeInput]::Drag($taskMain,($moving[0]+30),($moving[1]+12),($regular[0]+$regular[2]+30),($regular[1]+12))
    Wait-Rejected {(Tab 3)[1] -eq (Tab 1)[1]}
    $moving=Tab 3
    $pinned=Tab 2
    [PushSmokeInput]::Drag($taskMain,($moving[0]+30),($moving[1]+12),($pinned[0]+$pinned[2]+30),($pinned[1]+12))
    Wait-Rejected {(Tab 3)[1] -eq (Tab 2)[1]}

    for($i=0;$i -lt $longNames.Count;$i++){Select-Project $longNames[$i] 80 -Double}
    Wait-Rejected {$null -ne (Tab 8)}
    $regular=Tab 1
    [PushSmokeInput]::Wheel($taskMain,600,($regular[1]+12),1440)
    Start-Sleep -Milliseconds 240
    $regular=Tab 4
    $pinned=Tab 2
    [PushSmokeInput]::Wheel($taskMain,600,($pinned[1]+12),-480)
    Wait-Rejected {(Tab 4)[0] -lt $regular[0]}
    if((Tab 2)[0] -ne $pinned[0]){throw 'The pinned row moved while scrolling the ordinary row.'}
    for($i=0;$i -lt $longNames.Count;$i++){
        Select-Project $longNames[$i] 80 -Double
        Pin ($i+4)
    }
    Wait-Rejected { (Tab 8)[1] -eq (Tab 2)[1] -and (Tab 8)[0]+(Tab 8)[2] -le 1543 -and (Tab 4)[2] -lt 238 }
    $shortCompressed=(Tab 2)[2]
    $longCompressed=(Tab 4)[2]
    if($shortCompressed -lt $shortPreferred-18){throw 'A short file name lost width after the longer tabs could still be reduced.'}
    if([math]::Abs($longCompressed-(Tab 8)[2]) -gt 2){throw 'The longest tab labels did not reach a common width.'}
    Capture-Rejected '02-compressed-pins.png' $taskMain

    Invoke-TabMenu $taskMain (Tab 2) 1
    Wait-Rejected {(Find-Rejected 'main.rs') -ne [IntPtr]::Zero -and $null -ne (Detached 2)}
    $floating=Find-Rejected 'main.rs'
    $origin=[PushSmokeInput+Point]::new()
    $destination=[PushSmokeInput+Point]::new()
    $destination.X=450
    $destination.Y=340
    if(-not [PushSmokeInput]::ClientToScreen($taskMain,[ref]$origin) -or -not [PushSmokeInput]::ClientToScreen($floating,[ref]$destination)){
        throw 'Cannot locate the detached editor content.'
    }
    $from=Tab 1
    [PushSmokeInput]::Drag($taskMain,($from[0]+28),($from[1]+12),($destination.X-$origin.X),($destination.Y-$origin.Y))
    Wait-Rejected { $other=Detached 1; $null -ne $other -and $other[1] -gt ((Detached 2)[1]+30) }
    $dialog=Show-Settings
    [PushSmokeInput]::Click($dialog,255,142)
    [PushSmokeInput]::Keys($dialog,[int[]]@(13))
    Wait-Rejected { (Find-Rejected 'Settings') -eq [IntPtr]::Zero -and (Tab 2)[1] -gt ((Tab 0)[1]+30) -and (Detached 2)[1] -gt ((Detached 1)[1]+30) }
    Capture-Rejected '03-bottom-pins.png' $taskMain
    Capture-Rejected '04-detached-pins.png' $floating
    Stop-Rejected

    Start-Rejected 'pinned-row-restored' -FileLog -WithoutProject
    Wait-Rejected {
        $dock=Tab 2; $log=Tab 0; $float=Detached 2; $regular=Detached 1
        $null -ne $dock -and $null -ne $log -and $null -ne $float -and $null -ne $regular -and $dock[1] -gt ($log[1]+30) -and $float[1] -gt ($regular[1]+30)
    }
    $floating=Find-Rejected 'README.md'
    if($floating -eq [IntPtr]::Zero){throw 'The detached editor did not restore its selected file.'}
    Invoke-TabMenu $floating (Detached 2) 2
    Wait-Rejected { (Detached 2)[1] -eq (Detached 1)[1] }
    [ordered]@{result='passed'; fixture=$taskRepo; pin_row=$true; cross_row_drag=$true; independent_scroll=$true; compressed_pins=$true; short_preferred_width=$shortPreferred; short_compressed_width=$shortCompressed; long_compressed_width=$longCompressed; detached_rows=$true; bottom_order=$true; restored=$true; collapses_when_unpinned=$true} |
        ConvertTo-Json | Tee-Object -FilePath $taskResult
} catch {
    if($taskProcess -and -not $taskProcess.HasExited){Capture-Rejected 'failure.png' $taskMain}
    [ordered]@{result='failed';fixture=$taskRepo;error=$_.Exception.Message}|ConvertTo-Json|Set-Content -LiteralPath $taskResult
    throw
} finally { Stop-Rejected }
