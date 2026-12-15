$ErrorActionPreference='Stop'
if($env:RUSTGIT_ISOLATED_DESKTOP -ne '1'){
    & (Join-Path $PSScriptRoot 'native-desktop.ps1') -TestScript $PSCommandPath -OutputPath 'artifacts/editor-mapping-native-isolated.log'
    if($LASTEXITCODE -ne 0){throw 'The isolated editor mapping test failed. Read artifacts/editor-mapping-native-isolated.log.'}
    return
}
$taskRoot=Split-Path -Parent $PSScriptRoot
$taskRepo=Join-Path $taskRoot ('.references/editor-mapping-'+[guid]::NewGuid().ToString('N'))
$taskData=$taskRepo+'-app-data'
$taskArtifacts=Join-Path $taskRoot 'artifacts/editor-mapping-smoke'
[IO.Directory]::CreateDirectory($taskArtifacts)|Out-Null
$taskResult=Join-Path $taskArtifacts 'result.json'
[ordered]@{result='running';fixture=$taskRepo}|ConvertTo-Json|Set-Content -LiteralPath $taskResult
& python (Join-Path $PSScriptRoot 'create-fixture.py') $taskRepo
if($LASTEXITCODE -ne 0){throw 'Cannot create the editor mapping fixture.'}
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')
$taskCases=Get-Content -LiteralPath (Join-Path $taskRoot 'tests/data/editor-mapping-oracle.json') -Raw|ConvertFrom-Json
$taskPath=Join-Path $taskRepo 'src/main.rs'
function Prefix-At([string]$Text,[int]$Bytes){return [Text.Encoding]::UTF8.GetString([Text.Encoding]::UTF8.GetBytes($Text),0,$Bytes)}
function Is-GraphemeBoundary([string]$Text,[int]$Bytes){
    $offset=(Prefix-At $Text $Bytes).Length
    return $offset -eq $Text.Length -or $offset -in [Globalization.StringInfo]::ParseCombiningCharacters($Text)
}
function Go-Offset([string]$Text,[int]$Bytes){
    [PushSmokeInput]::Key($taskMain,36,$false,$true)
    $count=[Globalization.StringInfo]::ParseCombiningCharacters((Prefix-At $Text $Bytes)).Length
    if($count){$keys=[int[]]::new($count);for($i=0;$i -lt $count;$i++){$keys[$i]=39};[PushSmokeInput]::Keys($taskMain,$keys)}
}
function Save-MappingState($Expected,[string]$Phase){
    $pattern="EDITOR_STATE id=$taskId caret=(\d+) selection=(\d+)\.\.(\d+) anchor=(\d+)"
    $before=[regex]::Matches((Read-RejectedLog),$pattern).Count
    [PushSmokeInput]::Key($taskMain,83,$false,$true)
    Wait-Rejected { [regex]::Matches((Read-RejectedLog),$pattern).Count -gt $before -and (Read-RejectedText $taskPath) -ceq $Expected.text }
    $state=[regex]::Matches((Read-RejectedLog),$pattern)[-1]
    if([int]$state.Groups[1].Value -ne $Expected.caret -or [int]$state.Groups[2].Value -ne $Expected.start -or [int]$state.Groups[3].Value -ne $Expected.end){throw "The native editor mapping differs from Rebased: $Phase"}
}
try {
    [IO.File]::WriteAllText($taskPath,'initial')
    $taskIndex=[Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index')))
    $taskHead=Test-RejectedGit $taskRepo @('rev-parse','HEAD')
    $selected=@()
    $groups=$taskCases.PSObject.Properties|Where-Object {$_.Value.whole -and $_.Value.initial -cne $_.Value.states.after.text}|Group-Object {$_.Name -replace '-\d+$',''}
    foreach($group in $groups){
        $points=@($group.Group|Where-Object {$state=$_.Value.states.before;$state.start -eq $state.end -and $state.caret -gt 0 -and $state.caret -lt [Text.Encoding]::UTF8.GetByteCount($state.text) -and (Is-GraphemeBoundary $state.text $state.caret)})
        if($points.Count){$selected+=$points[[int][math]::Floor($points.Count/2)]}
        if($group.Name -notlike 'line-matrix-*'){
            $selected+=@($group.Group|Where-Object {$state=$_.Value.states.before;$state.start -eq 0 -and $state.end -eq [Text.Encoding]::UTF8.GetByteCount($state.text) -and $state.start -ne $state.end})
        }
    }
    if($selected.Count -ne 39){throw 'The native mapping subset must contain 39 cases.'}
    Start-Rejected 'editor-mapping'
    $taskId=0;$states=0;$results=@()
    foreach($property in $selected){
        $case=$property.Value;$name=$property.Name;$taskId++
        [IO.File]::WriteAllText($taskPath,$case.initial)
        Open-RecreatedEditorFile $taskId 160
        $before=$case.states.before
        if($before.start -ne $before.end){
            Go-Offset $before.text $(if($before.caret -eq 0){$before.end}else{0})
            [PushSmokeInput]::Key($taskMain,$(if($before.caret -eq 0){36}else{35}),$true,$true)
        } else {Go-Offset $before.text $before.caret}
        Save-MappingState $before ($name+' before');$states++
        [IO.File]::WriteAllText($taskPath,$case.states.after.text)
        Wait-Rejected {(Read-RejectedLog).Contains("EDITOR_REFRESH changed id=$taskId text_changed=true")}
        Save-MappingState $case.states.after ($name+' after');$states++
        [PushSmokeInput]::Key($taskMain,90,$false,$true)
        Save-MappingState $before ($name+' undo');$states++
        [PushSmokeInput]::Key($taskMain,89,$false,$true)
        Save-MappingState $case.states.after ($name+' redo');$states++
        if($name -like 'whole-lines-*'){Capture-Rejected ($name+'.png') $taskMain}
        [PushSmokeInput]::Key($taskMain,115,$false,$true)
        Wait-Rejected {(Read-RejectedLog).Contains("EDITOR closed id=$taskId ")}
        Remove-Item -LiteralPath $taskPath
        Wait-Rejected {(Read-RejectedLog).Contains("EDITOR forgotten id=$taskId ")}
        $results+=[ordered]@{name=$name;result='passed'}
    }
    if([Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index'))) -ne $taskIndex -or (Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $taskHead){throw 'Editor mapping changed HEAD or the index.'}
    [void][PushSmokeInput]::SendMessageW($taskMain,0x10,[IntPtr]::Zero,[IntPtr]::Zero)
    if(-not $taskProcess.WaitForExit(5000) -or $taskProcess.ExitCode -ne 0){throw 'The editor mapping fixture did not close normally.'}
    [ordered]@{result='passed';fixture=$taskRepo;cases=$results;states=$states;native_reference_match=$true;index_head_preserved=$true}|ConvertTo-Json -Depth 4|Tee-Object -FilePath $taskResult
} catch {
    if($taskProcess -and -not $taskProcess.HasExited){Capture-Rejected 'failure.png' $taskMain}
    [ordered]@{result='failed';fixture=$taskRepo;error=$_.Exception.Message}|ConvertTo-Json|Set-Content -LiteralPath $taskResult
    throw
} finally { Stop-Rejected }
