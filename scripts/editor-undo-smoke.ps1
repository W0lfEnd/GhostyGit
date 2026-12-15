$ErrorActionPreference='Stop'
if($env:RUSTGIT_ISOLATED_DESKTOP -ne '1'){
    & (Join-Path $PSScriptRoot 'native-desktop.ps1') -TestScript $PSCommandPath -OutputPath 'artifacts/editor-undo-isolated.log'
    if($LASTEXITCODE -ne 0){throw 'The isolated undo test failed. Read artifacts/editor-undo-isolated.log.'}
    return
}
$taskRoot=Split-Path -Parent $PSScriptRoot
$taskRepo=Join-Path $taskRoot ('.references/editor-undo-'+[guid]::NewGuid().ToString('N'))
$taskData=$taskRepo+'-app-data'
$taskArtifacts=Join-Path $taskRoot 'artifacts/editor-undo-smoke'
[IO.Directory]::CreateDirectory($taskArtifacts)|Out-Null
$taskResult=Join-Path $taskArtifacts 'result.json'
[ordered]@{result='running';fixture=$taskRepo}|ConvertTo-Json|Set-Content -LiteralPath $taskResult
& python (Join-Path $PSScriptRoot 'create-fixture.py') $taskRepo
if($LASTEXITCODE -ne 0){throw 'Cannot create the undo fixture.'}
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')
$taskCases=Get-Content -LiteralPath (Join-Path $taskRoot 'tests/data/focused-undo-oracle.json') -Raw|ConvertFrom-Json
$taskPath=Join-Path $taskRepo 'src/main.rs'
function Save-UndoState($Expected,[string]$Phase){
    $pattern="EDITOR_STATE id=$taskId caret=(\d+) selection=(\d+)\.\.(\d+) anchor=(\d+)"
    $before=[regex]::Matches((Read-RejectedLog),$pattern).Count
    [PushSmokeInput]::Key($taskMain,83,$false,$true)
    Wait-Rejected {
        [regex]::Matches((Read-RejectedLog),$pattern).Count -gt $before -and (Read-RejectedText $taskPath) -ceq $Expected.text
    }
    $state=[regex]::Matches((Read-RejectedLog),$pattern)[-1]
    if([int]$state.Groups[1].Value -ne $Expected.caret -or [int]$state.Groups[2].Value -ne $Expected.start -or [int]$state.Groups[3].Value -ne $Expected.end){
        throw "The native undo selection differs from Rebased: $Phase. Actual: $state. Expected caret=$($Expected.caret) selection=$($Expected.start)..$($Expected.end)"
    }
}
function Undo-Command([string]$Command){
    if($Command.StartsWith('T:')){[PushSmokeInput]::Type($taskMain,$Command.Substring(2));return}
    switch($Command){
        'K:EditorLeft' {[PushSmokeInput]::Key($taskMain,37)}
        'K:EditorRight' {[PushSmokeInput]::Key($taskMain,39)}
        'K:EditorLeftWithSelection' {[PushSmokeInput]::Key($taskMain,37,$true)}
        'K:EditorLineStart' {[PushSmokeInput]::Key($taskMain,36)}
        'K:EditorLineEnd' {[PushSmokeInput]::Key($taskMain,35)}
        'K:EditorUp' {[PushSmokeInput]::Key($taskMain,38)}
        'K:EditorBackSpace' {[PushSmokeInput]::Key($taskMain,8)}
        'K:EditorDelete' {[PushSmokeInput]::Key($taskMain,46)}
        'K:EditorEnter' {[PushSmokeInput]::Key($taskMain,13)}
        'K:EditorTab' {[PushSmokeInput]::Key($taskMain,9)}
        default {throw "The fixture command is unsupported: $Command"}
    }
}
try {
    [IO.File]::WriteAllText($taskPath,'initial')
    $taskIndex=[Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index')))
    $taskHead=Test-RejectedGit $taskRepo @('rev-parse','HEAD')
    Start-Rejected 'editor-undo'
    $taskId=0;$states=0;$results=@()
    foreach($property in $taskCases.PSObject.Properties){
        $case=$property.Value;$name=$property.Name;$taskId++
        [IO.File]::WriteAllText($taskPath,$case.initial)
        Open-RecreatedEditorFile $taskId 160
        [PushSmokeInput]::Key($taskMain,35,$false,$true)
        foreach($command in $case.commands){Undo-Command $command}
        Save-UndoState $case.states.after ($name+' after');$states++
        if($name -in @('unicode','typing-backspace','tab')){Capture-Rejected ($name+'-after.png') $taskMain}
        foreach($phase in $case.states.PSObject.Properties|Where-Object {$_.Name.StartsWith('undo')}){
            [PushSmokeInput]::Key($taskMain,90,$false,$true)
            Save-UndoState $phase.Value ($name+' '+$phase.Name);$states++
        }
        foreach($phase in $case.states.PSObject.Properties|Where-Object {$_.Name.StartsWith('redo')}){
            [PushSmokeInput]::Key($taskMain,89,$false,$true)
            Save-UndoState $phase.Value ($name+' '+$phase.Name);$states++
        }
        [PushSmokeInput]::Key($taskMain,115,$false,$true)
        Wait-Rejected {(Read-RejectedLog).Contains("EDITOR closed id=$taskId ")}
        Remove-Item -LiteralPath $taskPath
        Wait-Rejected {(Read-RejectedLog).Contains("EDITOR forgotten id=$taskId ")}
        $results+=[ordered]@{name=$name;result='passed'}
    }
    if($states -ne 78 -or $results.Count -ne 16){throw 'The undo state count differs from the reference.'}
    if([Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index'))) -ne $taskIndex){throw 'Undo changed the index.'}
    if((Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $taskHead){throw 'Undo changed HEAD.'}
    [void][PushSmokeInput]::SendMessageW($taskMain,0x10,[IntPtr]::Zero,[IntPtr]::Zero)
    if(-not $taskProcess.WaitForExit(5000) -or $taskProcess.ExitCode -ne 0){throw 'The undo fixture did not close normally.'}
    [ordered]@{result='passed';fixture=$taskRepo;cases=$results;states=$states;native_reference_match=$true;index_head_preserved=$true}|ConvertTo-Json -Depth 4|Tee-Object -FilePath $taskResult
} catch {
    if($taskProcess -and -not $taskProcess.HasExited){Capture-Rejected 'failure.png' $taskMain}
    [ordered]@{result='failed';fixture=$taskRepo;error=$_.Exception.Message}|ConvertTo-Json|Set-Content -LiteralPath $taskResult
    throw
} finally { Stop-Rejected }
