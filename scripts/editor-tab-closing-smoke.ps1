$ErrorActionPreference='Stop'
if($env:RUSTGIT_ISOLATED_DESKTOP -ne '1'){
    & (Join-Path $PSScriptRoot 'native-desktop.ps1') -TestScript $PSCommandPath -OutputPath 'artifacts/editor-tab-closing-native.log'
    if($LASTEXITCODE -ne 0){throw 'The native editor tab closing test failed.'}
    return
}

$taskRoot=Split-Path -Parent $PSScriptRoot
$taskRepo=Join-Path $taskRoot ('.references/editor-tab-closing-'+[guid]::NewGuid().ToString('N'))
$taskData=$taskRepo+'-app-data'
$taskArtifacts=Join-Path $taskRoot 'artifacts/editor-tab-closing-smoke'
[IO.Directory]::CreateDirectory($taskArtifacts)|Out-Null
$taskResult=Join-Path $taskArtifacts 'result.json'
$settingsFile=Join-Path $taskData 'editor-tabs.json'
& python (Join-Path $PSScriptRoot 'create-fixture.py') $taskRepo
if($LASTEXITCODE -ne 0){throw 'Cannot create the editor tab closing fixture.'}
$files=@(1..6|ForEach-Object{"close-fixture-$_.txt"})
foreach($file in $files){[IO.File]::WriteAllText((Join-Path $taskRepo $file),"$file`n")}
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')

function Area([string]$Pattern){
    $found=[regex]::Matches((Read-RejectedLog),$Pattern+' x=([\d.-]+) y=([\d.-]+) width=([\d.]+) height=([\d.]+)')
    if($found.Count){return [int[]]@(1..4|ForEach-Object{[math]::Round([double]$found[-1].Groups[$_].Value)})}
    return $null
}
function Open-ProjectFile([string]$Name,[int]$Id){
    $pattern='PROJECT_ROW index=\d+ path='+[regex]::Escape(($Name|ConvertTo-Json -Compress))+' directory=false expanded=false'
    Wait-Rejected {$null -ne (Area $pattern)}
    $area=Area $pattern
    [PushSmokeInput]::Click($taskMain,($area[0]+85),($area[1]+12))
    Start-Sleep -Milliseconds 65
    [PushSmokeInput]::Click($taskMain,($area[0]+85),($area[1]+12))
    Wait-Rejected {(Read-RejectedLog).Contains("EDITOR active=$Id ")}
}
function Select-Tab([int]$Id){
    $mark=(Read-RejectedLog).Length
    $tab=Area "EDITOR_TAB id=$Id"
    [PushSmokeInput]::Click($taskMain,($tab[0]+28),($tab[1]+12))
    Wait-Rejected {(Read-RejectedLog).Substring($mark).Contains("EDITOR active=$Id ")}
}
function Close-ActiveTab([int]$Closing,[int]$Next){
    $mark=(Read-RejectedLog).Length
    [PushSmokeInput]::Key($taskMain,115,$false,$true)
    Wait-Rejected {
        $events=(Read-RejectedLog).Substring($mark)
        $events.Contains("EDITOR closed id=$Closing ") -and $events.Contains("EDITOR active=$Next ")
    }
}
function Set-AfterClose([string]$Mode,[int]$Y){
    $log=Area 'EDITOR_TAB id=0'
    [PushSmokeInput]::RightClick($taskMain,($log[0]+22),($log[1]+12))
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Keys($taskMain,[int[]]@(35,38,13))
    Wait-Rejected {(Find-Rejected 'Settings') -ne [IntPtr]::Zero -and -not [PushSmokeInput]::IsWindowEnabled($taskMain)}
    $dialog=Find-Rejected 'Settings'
    [PushSmokeInput]::Wheel($dialog,308,369,-2400)
    Capture-Rejected "closing-policy-$Mode.png" $dialog
    [PushSmokeInput]::Click($dialog,111,$Y)
    [PushSmokeInput]::Keys($dialog,[int[]]@(13))
    Wait-Rejected {(Find-Rejected 'Settings') -eq [IntPtr]::Zero}
    $saved=Read-RejectedText $settingsFile
    if(-not $saved -or ($saved|ConvertFrom-Json).after_close -ne $Mode){throw "The $Mode closing policy was not saved."}
}

try {
    Start-Rejected 'after-close' -FileLog
    [PushSmokeInput]::Click($taskMain,19,103)
    for($i=0;$i -lt $files.Count;$i++){Open-ProjectFile $files[$i] ($i+1)}
    Select-Tab 3
    Close-ActiveTab 3 2
    Set-AfterClose 'Right' 365
    Select-Tab 5
    Close-ActiveTab 5 6
    Set-AfterClose 'Recent' 391
    Select-Tab 1
    Select-Tab 4
    Select-Tab 2
    Select-Tab 6
    Stop-Rejected

    Start-Rejected 'after-close-restored' -FileLog -WithoutProject
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR_SESSION loaded id=6')}
    if((Read-RejectedLog) -match 'EDITOR_SESSION loaded id=[124](?:\s|$)'){throw 'The restored session read inactive tabs.'}
    Close-ActiveTab 6 2
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR_SESSION loaded id=2')}
    if((Read-RejectedLog) -match 'EDITOR_SESSION loaded id=[14](?:\s|$)'){throw 'Closing a tab read an inactive file.'}

    $tab=Area 'EDITOR_TAB id=1'
    $mark=(Read-RejectedLog).Length
    [PushSmokeInput]::RightClick($taskMain,($tab[0]+26),($tab[1]+12))
    Start-Sleep -Milliseconds 140
    [PushSmokeInput]::Keys($taskMain,[int[]]@(36,40,13))
    Wait-Rejected {
        $events=(Read-RejectedLog).Substring($mark)
        $events.Contains('EDITOR closed id=2 ') -and $events.Contains('EDITOR closed id=4 ') -and $events.Contains('EDITOR_SESSION loaded id=1')
    }
    if((Read-RejectedLog).Substring($mark) -match 'EDITOR active=4 |EDITOR_SESSION loaded id=4'){throw 'Close Other Tabs activated a tab that it was closing.'}
    Close-ActiveTab 1 0
    [ordered]@{result='passed';fixture=$taskRepo; default_left=$true; right=$true; recent_restored=$true; loaded_only_selected=$true; closes_others_without_transient_selection=$true; returns_to_log=$true} |
        ConvertTo-Json | Tee-Object -FilePath $taskResult
} catch {
    if($taskProcess -and -not $taskProcess.HasExited){Capture-Rejected 'failure.png' $taskMain}
    [ordered]@{result='failed';fixture=$taskRepo;error=$_.Exception.Message}|ConvertTo-Json|Set-Content -LiteralPath $taskResult
    throw
} finally { Stop-Rejected }
