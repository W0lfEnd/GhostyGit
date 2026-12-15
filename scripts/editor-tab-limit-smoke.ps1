$ErrorActionPreference='Stop'
if($env:RUSTGIT_ISOLATED_DESKTOP -ne '1'){
    & (Join-Path $PSScriptRoot 'native-desktop.ps1') -TestScript $PSCommandPath -OutputPath 'artifacts/editor-tab-limit-native.log'
    if($LASTEXITCODE -ne 0){throw 'The native editor tab limit test failed.'}
    return
}

$taskRoot=Split-Path -Parent $PSScriptRoot
$taskRepo=Join-Path $taskRoot ('.references/editor-tab-limit-'+[guid]::NewGuid().ToString('N'))
$taskData=$taskRepo+'-app-data'
$taskArtifacts=Join-Path $taskRoot 'artifacts/editor-tab-limit-smoke'
[IO.Directory]::CreateDirectory($taskArtifacts)|Out-Null
$taskResult=Join-Path $taskArtifacts 'result.json'
$settingsFile=Join-Path $taskData 'editor-tabs.json'
& python (Join-Path $PSScriptRoot 'create-fixture.py') $taskRepo
if($LASTEXITCODE -ne 0){throw 'Cannot create the editor tab limit fixture.'}
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')
$files=@(1..6|ForEach-Object{"limit-fixture-$_.txt"})
foreach($file in $files){[IO.File]::WriteAllText((Join-Path $taskRepo $file),"$file`n")}
$null=Test-RejectedGit $taskRepo (@('add','--')+$files)
$null=Test-RejectedGit $taskRepo @('commit','--no-gpg-sign','-m','Add files for the tab limit')
[IO.File]::AppendAllText((Join-Path $taskRepo $files[0]),"working tree change`n")

function Area([string]$Pattern){
    $found=[regex]::Matches((Read-RejectedLog),$Pattern+' x=([\d.-]+) y=([\d.-]+) width=([\d.]+) height=([\d.]+)')
    if($found.Count){return [int[]]@(1..4|ForEach-Object{[math]::Round([double]$found[-1].Groups[$_].Value)})}
    return $null
}
function Open-File([int]$Position,[int]$Id){
    $name=$files[$Position-1]
    $pattern='PROJECT_ROW index=\d+ path='+[regex]::Escape(($name|ConvertTo-Json -Compress))+' directory=false expanded=false'
    Wait-Rejected {$null -ne (Area $pattern)}
    $area=Area $pattern
    $mark=(Read-RejectedLog).Length
    [PushSmokeInput]::Click($taskMain,($area[0]+85),($area[1]+12))
    Start-Sleep -Milliseconds 65
    [PushSmokeInput]::Click($taskMain,($area[0]+85),($area[1]+12))
    Wait-Rejected {(Read-RejectedLog).Substring($mark).Contains("EDITOR active=$Id ")}
}
function Tab-Menu([int]$Id,[int]$Up){
    Wait-Rejected {$null -ne (Area "EDITOR_TAB id=$Id")}
    $tab=Area "EDITOR_TAB id=$Id"
    [PushSmokeInput]::RightClick($taskMain,($tab[0]+26),($tab[1]+12))
    Start-Sleep -Milliseconds 140
    $keys=@(35)
    for($i=0;$i -lt $Up;$i++){$keys+=38}
    [PushSmokeInput]::Keys($taskMain,[int[]]@($keys+13))
}
function Set-Limit([int]$Limit,[string]$Policy,[switch]$ReopenEnabled,[switch]$TestInvalid){
    Tab-Menu 0 ([int]$ReopenEnabled.IsPresent)
    Wait-Rejected {(Find-Rejected 'Settings') -ne [IntPtr]::Zero -and -not [PushSmokeInput]::IsWindowEnabled($taskMain)}
    $dialog=Find-Rejected 'Settings'
    [PushSmokeInput]::Wheel($dialog,316,366,-2400)
    Capture-Rejected "policy-$Limit.png" $dialog
    [PushSmokeInput]::Click($dialog,118,$(if($Policy -eq 'Unchanged'){255}else{281}))
    [PushSmokeInput]::Click($dialog,102,195)
    if($TestInvalid){
        [PushSmokeInput]::Key($dialog,65,$false,$true)
        [PushSmokeInput]::Type($dialog,'0')
        [PushSmokeInput]::Click($dialog,468,453)
        Start-Sleep -Milliseconds 220
        if((Find-Rejected 'Settings') -eq [IntPtr]::Zero -or (Test-Path -LiteralPath $settingsFile)){throw 'The dialog accepted an invalid tab limit.'}
        [PushSmokeInput]::Wheel($dialog,316,366,-2400)
        Start-Sleep -Milliseconds 240
        [PushSmokeInput]::Click($dialog,102,175)
    }
    [PushSmokeInput]::Key($dialog,65,$false,$true)
    [PushSmokeInput]::Type($dialog,"$Limit")
    [PushSmokeInput]::Click($dialog,468,453)
    Wait-Rejected {(Find-Rejected 'Settings') -eq [IntPtr]::Zero}
    $saved=Read-RejectedText $settingsFile|ConvertFrom-Json
    if($saved.tab_limit -ne $Limit -or $saved.overflow -ne $Policy){throw 'The closing policy was not saved.'}
}

try {
    Start-Rejected 'tab-limit' -FileLog
    [PushSmokeInput]::Click($taskMain,19,103)
    Set-Limit 2 'Unchanged' -TestInvalid
    Open-File 1 1
    Open-File 2 2
    Open-File 3 3
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR_LIMIT closed group=0 id=2 keep=3')}
    if(-not (Read-RejectedLog).Contains('EDITOR forgotten id=2')){throw 'The clean document remained cached.'}
    Tab-Menu 1 3
    Wait-Rejected {(Read-RejectedLog).Contains('TAB_MENU action=Pin target=Editor(1)')}
    Open-File 4 4
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR_LIMIT closed group=0 id=3 keep=4')}
    Set-Limit 1 'Unused' -ReopenEnabled
    $tab=Area 'EDITOR_TAB id=4'
    [PushSmokeInput]::Click($taskMain,($tab[0]+26),($tab[1]+12))
    Start-Sleep -Milliseconds 180
    [PushSmokeInput]::Type($taskMain,'draft retained ')
    Open-File 5 5
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR_LIMIT closed group=0 id=4 keep=5')}
    $log=Read-RejectedLog
    if(-not $log.Contains('EDITOR cached id=4 dirty=true') -or $log.Contains('EDITOR forgotten id=4')){throw 'The draft was evicted when its tab closed.'}
    if($log.Contains('EDITOR closed id=1 ')){throw 'The pinned file closed automatically.'}
    $draftPath=Join-Path $taskRepo $files[3]
    if((Read-RejectedText $draftPath).Contains('draft retained')){throw 'The auto-close wrote a draft to disk.'}
    [PushSmokeInput]::Key($taskMain,84,$true,$true)
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR reopened id=4') -and (Read-RejectedLog).Contains('EDITOR_LIMIT closed group=0 id=5 keep=4')}
    [PushSmokeInput]::Key($taskMain,83,$false,$true)
    Wait-Rejected {(Read-RejectedText $draftPath) -like '*draft retained*'}
    Stop-Rejected

    Start-Rejected 'tab-limit-restored' -FileLog -WithoutProject
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR_SESSION loaded id=4')}
    $saved=Read-RejectedText $settingsFile|ConvertFrom-Json
    if($saved.tab_limit -ne 1 -or $saved.overflow -ne 'Unused'){throw 'The closing policy did not survive restart.'}
    if((Read-RejectedLog).Contains('EDITOR_SESSION loaded id=1')){throw 'The inactive pinned file was loaded on restart.'}
    [PushSmokeInput]::Click($taskMain,19,103)
    Set-Limit 3 'Unused'
    Open-File 5 5
    $mark=(Read-RejectedLog).Length
    $tab=Area 'EDITOR_TAB id=4'
    [PushSmokeInput]::Click($taskMain,($tab[0]+26),($tab[1]+12))
    Wait-Rejected {(Read-RejectedLog).Substring($mark).Contains('EDITOR active=4 ')}
    Open-File 6 6
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR_LIMIT closed group=0 id=5 keep=6')}
    [ordered]@{result='passed';fixture=$taskRepo; validated_range=$true; unchanged_first=$true; unused_first=$true; releases_clean_documents=$true; keeps_pinned_and_active=$true; draft_reopened=$true; settings_restored=$true; restored_inactive_file_stays_cold=$true} |
        ConvertTo-Json | Tee-Object -FilePath $taskResult
} catch {
    if($taskProcess -and -not $taskProcess.HasExited){
        $dialog=Find-Rejected 'Settings'
        if($dialog -ne [IntPtr]::Zero){Capture-Rejected 'dialog-failure.png' $dialog}
        Capture-Rejected 'failure.png' $taskMain
    }
    [ordered]@{result='failed';fixture=$taskRepo;error=$_.Exception.Message}|ConvertTo-Json|Set-Content -LiteralPath $taskResult
    throw
} finally { Stop-Rejected }
