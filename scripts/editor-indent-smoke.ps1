$ErrorActionPreference='Stop'
if($env:RUSTGIT_ISOLATED_DESKTOP -ne '1'){
    & (Join-Path $PSScriptRoot 'native-desktop.ps1') -TestScript $PSCommandPath -OutputPath 'artifacts/editor-indent-isolated.log'
    if($LASTEXITCODE -ne 0){throw 'The isolated indentation test failed. Read artifacts/editor-indent-isolated.log.'}
    return
}
$taskRoot=Split-Path -Parent $PSScriptRoot
$taskRepo=Join-Path $taskRoot ('.references/editor-indent-'+[guid]::NewGuid().ToString('N'))
$taskData=$taskRepo+'-app-data'
$taskArtifacts=Join-Path $taskRoot 'artifacts/editor-indent-smoke'
[IO.Directory]::CreateDirectory($taskArtifacts)|Out-Null
$taskResult=Join-Path $taskArtifacts 'result.json'
[ordered]@{result='running';fixture=$taskRepo}|ConvertTo-Json|Set-Content -LiteralPath $taskResult
& python (Join-Path $PSScriptRoot 'create-fixture.py') $taskRepo
if($LASTEXITCODE -ne 0){throw 'Cannot create the indentation fixture.'}
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')
$taskCases=Get-Content -LiteralPath (Join-Path $taskRoot 'tests/data/indent-oracle.json') -Raw|ConvertFrom-Json
$taskPath=Join-Path $taskRepo 'src/main.rs'
function Save-IndentState($Expected,[string]$Phase){
    $pattern="EDITOR_STATE id=$taskId caret=(\d+) selection=(\d+)\.\.(\d+) anchor=(\d+)"
    $before=[regex]::Matches((Read-RejectedLog),$pattern).Count
    [PushSmokeInput]::Key($taskMain,83,$false,$true)
    Wait-Rejected {
        [regex]::Matches((Read-RejectedLog),$pattern).Count -gt $before -and (Read-RejectedText $taskPath) -ceq $Expected.text
    }
    $state=[regex]::Matches((Read-RejectedLog),$pattern)[-1]
    if([int]$state.Groups[1].Value -ne $Expected.caret -or [int]$state.Groups[2].Value -ne $Expected.start -or [int]$state.Groups[3].Value -ne $Expected.end){
        throw "The native indentation selection differs from Rebased: $Phase. Actual: $state. Expected caret=$($Expected.caret) selection=$($Expected.start)..$($Expected.end)"
    }
}
function Indent-Command([string]$Command){
    if($Command.StartsWith('S:')){
        $offsets=$Command.Substring(2).Split(',')
        $length=[IO.File]::ReadAllText($taskPath).Length
        $start=if($offsets[0] -eq 'all'){$length}else{[int]$offsets[0]}
        $end=if($offsets[1] -eq 'all'){$length}else{[int]$offsets[1]}
        [PushSmokeInput]::Key($taskMain,36,$false,$true)
        for($i=0;$i -lt $start;$i++){[PushSmokeInput]::Key($taskMain,39)}
        $direction=if($end -ge $start){39}else{37}
        for($i=0;$i -lt [Math]::Abs($end-$start);$i++){[PushSmokeInput]::Key($taskMain,$direction,$true)}
        return
    }
    switch($Command){
        'K:Tab' {[PushSmokeInput]::Key($taskMain,9)}
        'K:ShiftTab' {[PushSmokeInput]::Key($taskMain,9,$true)}
        default {throw "The indentation command is unsupported: $Command"}
    }
}
try {
    [IO.File]::WriteAllText($taskPath,'initial')
    $taskIndex=[Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index')))
    $taskHead=Test-RejectedGit $taskRepo @('rev-parse','HEAD')
    Start-Rejected 'editor-indent'
    $taskId=0;$states=0;$results=@()
    foreach($property in $taskCases.PSObject.Properties){
        $case=$property.Value;$name=$property.Name;$taskId++
        [IO.File]::WriteAllText($taskPath,$case.initial)
        Open-RecreatedEditorFile $taskId 160
        [PushSmokeInput]::Key($taskMain,35,$false,$true)
        foreach($command in $case.commands){Indent-Command $command}
        Save-IndentState $case.states.after ($name+' after');$states++
        if($name -in @('unicode','repeated-reversed','mixed-unindent')){Capture-Rejected ($name+'-after.png') $taskMain}
        foreach($phase in $case.states.PSObject.Properties|Where-Object {$_.Name.StartsWith('undo')}){
            [PushSmokeInput]::Key($taskMain,90,$false,$true)
            Save-IndentState $phase.Value ($name+' '+$phase.Name);$states++
        }
        foreach($phase in $case.states.PSObject.Properties|Where-Object {$_.Name.StartsWith('redo')}){
            [PushSmokeInput]::Key($taskMain,89,$false,$true)
            Save-IndentState $phase.Value ($name+' '+$phase.Name);$states++
        }
        [PushSmokeInput]::Key($taskMain,115,$false,$true)
        Wait-Rejected {(Read-RejectedLog).Contains("EDITOR closed id=$taskId ")}
        Remove-Item -LiteralPath $taskPath
        Wait-Rejected {(Read-RejectedLog).Contains("EDITOR forgotten id=$taskId ")}
        $results+=[ordered]@{name=$name;result='passed'}
    }
    if($states -ne 98 -or $results.Count -ne 32){throw 'The indentation state count differs from the reference.'}
    if([Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index'))) -ne $taskIndex){throw 'Indentation changed the index.'}
    if((Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $taskHead){throw 'Indentation changed HEAD.'}
    [void][PushSmokeInput]::SendMessageW($taskMain,0x10,[IntPtr]::Zero,[IntPtr]::Zero)
    if(-not $taskProcess.WaitForExit(5000) -or $taskProcess.ExitCode -ne 0){throw 'The indentation fixture did not close normally.'}
    [ordered]@{result='passed';fixture=$taskRepo;cases=$results;states=$states;native_reference_match=$true;index_head_preserved=$true}|ConvertTo-Json -Depth 4|Tee-Object -FilePath $taskResult
} catch {
    if($taskProcess -and -not $taskProcess.HasExited){Capture-Rejected 'failure.png' $taskMain}
    [ordered]@{result='failed';fixture=$taskRepo;error=$_.Exception.Message}|ConvertTo-Json|Set-Content -LiteralPath $taskResult
    throw
} finally { Stop-Rejected }
