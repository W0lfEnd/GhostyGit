$ErrorActionPreference='Stop'
if($env:RUSTGIT_ISOLATED_DESKTOP -ne '1'){
    & (Join-Path $PSScriptRoot 'native-desktop.ps1') -TestScript $PSCommandPath -OutputPath 'artifacts/editor-caret-isolated.log'
    if($LASTEXITCODE -ne 0){throw 'The isolated caret history test failed. Read artifacts/editor-caret-isolated.log.'}
    return
}
$taskRoot=Split-Path -Parent $PSScriptRoot
$taskRepo=Join-Path $taskRoot ('.references/editor-caret-'+[guid]::NewGuid().ToString('N'))
$taskData=$taskRepo+'-app-data'
$taskArtifacts=Join-Path $taskRoot 'artifacts/editor-caret-smoke'
[IO.Directory]::CreateDirectory($taskArtifacts)|Out-Null
$taskResult=Join-Path $taskArtifacts 'result.json'
[ordered]@{result='running';fixture=$taskRepo}|ConvertTo-Json|Set-Content -LiteralPath $taskResult
& python (Join-Path $PSScriptRoot 'create-fixture.py') $taskRepo
if($LASTEXITCODE -ne 0){throw 'Cannot create the caret history fixture.'}
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')
$taskCases=Get-Content -LiteralPath (Join-Path $taskRoot 'tests/data/caret-oracle.json') -Raw|ConvertFrom-Json
$taskPath=Join-Path $taskRepo 'src/main.rs'
function Save-CaretState($Expected,[string]$Phase){
    $pattern="EDITOR_STATE id=$taskId caret=(\d+) selection=(\d+)\.\.(\d+) anchor=(\d+)"
    $before=[regex]::Matches((Read-RejectedLog),$pattern).Count
    [PushSmokeInput]::Key($taskMain,83,$false,$true)
    Wait-Rejected {
        [regex]::Matches((Read-RejectedLog),$pattern).Count -gt $before -and (Read-RejectedText $taskPath) -ceq $Expected.text
    }
    $state=[regex]::Matches((Read-RejectedLog),$pattern)[-1]
    if([int]$state.Groups[1].Value -ne $Expected.caret -or [int]$state.Groups[2].Value -ne $Expected.start -or [int]$state.Groups[3].Value -ne $Expected.end){
        throw "The native caret history selection differs from Rebased: $Phase. Actual: $state. Expected caret=$($Expected.caret) selection=$($Expected.start)..$($Expected.end)"
    }
}
function Caret-Command([string]$Command){
    if($Command.StartsWith('T:')){[PushSmokeInput]::Type($taskMain,$Command.Substring(2));return}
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
        'U' {[PushSmokeInput]::Key($taskMain,90,$false,$true)}
        'R' {[PushSmokeInput]::Key($taskMain,89,$false,$true)}
        'K:EditorLeft' {[PushSmokeInput]::Key($taskMain,37)}
        'K:EditorLineStart' {[PushSmokeInput]::Key($taskMain,36)}
        'K:EditorLineEnd' {[PushSmokeInput]::Key($taskMain,35)}
        'K:EditorDown' {[PushSmokeInput]::Key($taskMain,40)}
        'K:EditorBackSpace' {[PushSmokeInput]::Key($taskMain,8)}
        default {throw "The caret history command is unsupported: $Command"}
    }
}
try {
    [IO.File]::WriteAllText($taskPath,'initial')
    $taskIndex=[Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index')))
    $taskHead=Test-RejectedGit $taskRepo @('rev-parse','HEAD')
    Start-Rejected 'editor-caret'
    $taskId=0;$states=0;$results=@()
    foreach($property in $taskCases.PSObject.Properties|Where-Object {-not $_.Value.transparent}){
        $case=$property.Value;$name=$property.Name;$taskId++
        [IO.File]::WriteAllText($taskPath,$case.initial)
        Open-RecreatedEditorFile $taskId 160
        [PushSmokeInput]::Key($taskMain,35,$false,$true)
        $step=0
        foreach($command in $case.commands){
            $step++
            $stamp=[IO.File]::GetLastWriteTimeUtc($taskPath)
            $before=[IO.File]::ReadAllText($taskPath)
            Caret-Command $command
            $phase='step'+$step
            $expected=$case.states.$phase
            Save-CaretState $expected ($name+' '+$phase);$states++
            if($command -in @('U','R') -and $before -ceq $expected.text -and [IO.File]::GetLastWriteTimeUtc($taskPath) -ne $stamp){throw 'Selection-only history wrote the unchanged file.'}
            if($name -in @('typing-left','indent-moved') -and $command -eq 'U' -and $before -ceq $expected.text){Capture-Rejected ($name+'-restored.png') $taskMain}
        }
        [PushSmokeInput]::Key($taskMain,115,$false,$true)
        Wait-Rejected {(Read-RejectedLog).Contains("EDITOR closed id=$taskId ")}
        Remove-Item -LiteralPath $taskPath
        Wait-Rejected {(Read-RejectedLog).Contains("EDITOR forgotten id=$taskId ")}
        $results+=[ordered]@{name=$name;result='passed'}
    }
    if($states -ne 94 -or $results.Count -ne 15){throw 'The caret history state count differs from the reference.'}
    if([Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index'))) -ne $taskIndex){throw 'Indentation changed the index.'}
    if((Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $taskHead){throw 'Indentation changed HEAD.'}
    [void][PushSmokeInput]::SendMessageW($taskMain,0x10,[IntPtr]::Zero,[IntPtr]::Zero)
    if(-not $taskProcess.WaitForExit(5000) -or $taskProcess.ExitCode -ne 0){throw 'The caret history fixture did not close normally.'}
    [ordered]@{result='passed';fixture=$taskRepo;cases=$results;states=$states;native_reference_match=$true;index_head_preserved=$true}|ConvertTo-Json -Depth 4|Tee-Object -FilePath $taskResult
} catch {
    if($taskProcess -and -not $taskProcess.HasExited){Capture-Rejected 'failure.png' $taskMain}
    [ordered]@{result='failed';fixture=$taskRepo;error=$_.Exception.Message}|ConvertTo-Json|Set-Content -LiteralPath $taskResult
    throw
} finally { Stop-Rejected }
