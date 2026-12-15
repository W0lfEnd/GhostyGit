$ErrorActionPreference='Stop'
if($env:RUSTGIT_ISOLATED_DESKTOP -ne '1'){
    & (Join-Path $PSScriptRoot 'native-desktop.ps1') -TestScript $PSCommandPath -OutputPath 'artifacts/editor-navigation-native-isolated.log'
    if($LASTEXITCODE -ne 0){throw 'The isolated navigation test failed. Read artifacts/editor-navigation-native-isolated.log.'}
    return
}
$taskRoot=Split-Path -Parent $PSScriptRoot
$taskRepo=Join-Path $taskRoot ('.references/editor-navigation-'+[guid]::NewGuid().ToString('N'))
$taskData=$taskRepo+'-app-data'
$taskArtifacts=Join-Path $taskRoot 'artifacts/editor-navigation-smoke'
[IO.Directory]::CreateDirectory($taskArtifacts)|Out-Null
$taskResult=Join-Path $taskArtifacts 'result.json'
[ordered]@{result='running';fixture=$taskRepo}|ConvertTo-Json|Set-Content -LiteralPath $taskResult
& python (Join-Path $PSScriptRoot 'create-fixture.py') $taskRepo
if($LASTEXITCODE -ne 0){throw 'Cannot create the navigation fixture.'}
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')
$taskCases=Get-Content -LiteralPath (Join-Path $taskRoot 'tests/data/navigation-oracle.json') -Raw|ConvertFrom-Json
function Save-NavigationState($Expected,[string]$Phase){
    $pattern="EDITOR_STATE id=$taskId caret=(\d+) selection=(\d+)\.\.(\d+) anchor=(\d+)"
    $before=[regex]::Matches((Read-RejectedLog),$pattern).Count
    [PushSmokeInput]::Key($taskMain,83,$false,$true)
    Wait-Rejected {[regex]::Matches((Read-RejectedLog),$pattern).Count -gt $before -and (Read-RejectedText $taskPath) -ceq $Expected.text}
    $state=[regex]::Matches((Read-RejectedLog),$pattern)[-1]
    if([int]$state.Groups[1].Value -ne $Expected.caret -or [int]$state.Groups[2].Value -ne $Expected.start -or [int]$state.Groups[3].Value -ne $Expected.end){throw "The native navigation differs from Rebased: $Phase. Actual $state. Expected caret=$($Expected.caret) selection=$($Expected.start)..$($Expected.end)"}
}
function Navigation-Command([string]$Command){
    if($Command.StartsWith('S:')){
        $text=Read-RejectedText $taskPath
        $offsets=$Command.Substring(2).Split(',')
        $start=if($offsets[0] -eq 'all'){$text.Length}else{[int]$offsets[0]}
        $end=if($offsets[1] -eq 'all'){$text.Length}else{[int]$offsets[1]}
        [PushSmokeInput]::Key($taskMain,36,$false,$true)
        $steps=[Globalization.StringInfo]::ParseCombiningCharacters($text.Substring(0,$start)).Length
        for($i=0;$i -lt $steps;$i++){[PushSmokeInput]::Key($taskMain,39)}
        $steps=[Globalization.StringInfo]::ParseCombiningCharacters($text.Substring([math]::Min($start,$end),[math]::Abs($end-$start))).Length
        for($i=0;$i -lt $steps;$i++){[PushSmokeInput]::Key($taskMain,$(if($end -ge $start){39}else{37}),$true)}
        return
    }
    if($Command -in @('U','R')){[PushSmokeInput]::Key($taskMain,$(if($Command -eq 'U'){90}else{89}),$false,$true);return}
    $action=$Command.Substring(2)
    $select=$action.EndsWith('WithSelection')
    $ctrl=$action.Contains('Word') -or $action.StartsWith('EditorText')
    $key=switch -Regex ($action){
        '^EditorDeleteToWordStart$' {8;break}
        '^EditorDeleteToWordEnd$' {46;break}
        '^Editor(PreviousWord|Left)' {37;break}
        '^Editor(NextWord|Right)' {39;break}
        '^EditorUp' {38;break}
        '^EditorDown' {40;break}
        '^Editor(LineStart|TextStart)' {36;break}
        '^Editor(LineEnd|TextEnd)' {35;break}
        default {throw "Unsupported navigation fixture action: $action"}
    }
    [PushSmokeInput]::Key($taskMain,[int]$key,$select,$ctrl)
}
try {
    $taskIndex=[Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index')))
    $taskHead=Test-RejectedGit $taskRepo @('rev-parse','HEAD')
    Start-Rejected 'editor-navigation'
    $taskId=0;$states=0;$results=@()
    foreach($property in $taskCases.PSObject.Properties){
        $case=$property.Value;$name=$property.Name;$taskId++
        $taskPath=Join-Path $taskRepo $(if($case.rust){'src/main.rs'}else{'README.md'})
        [IO.File]::WriteAllText($taskPath,$case.initial)
        Open-RecreatedEditorFile $taskId $(if($case.rust){160}else{186})
        [PushSmokeInput]::Key($taskMain,35,$false,$true)
        $step=0
        foreach($command in $case.commands){
            $step++;Navigation-Command $command
            Save-NavigationState $case.states.('step'+$step) ($name+' '+$command+' step'+$step);$states++
        }
        if($name -in @('home-select','vertical-selection','rust-word-strings')){Capture-Rejected ($name+'.png') $taskMain}
        [PushSmokeInput]::Key($taskMain,115,$false,$true)
        Wait-Rejected {(Read-RejectedLog).Contains("EDITOR closed id=$taskId ")}
        Remove-Item -LiteralPath $taskPath
        Wait-Rejected {(Read-RejectedLog).Contains("EDITOR forgotten id=$taskId ")}
        $results+=[ordered]@{name=$name;result='passed'}
    }
    if($states -ne 428 -or $results.Count -ne 60){throw 'The native navigation case count changed.'}
    if([Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index'))) -ne $taskIndex -or (Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $taskHead){throw 'Navigation changed HEAD or the index.'}
    [void][PushSmokeInput]::SendMessageW($taskMain,0x10,[IntPtr]::Zero,[IntPtr]::Zero)
    if(-not $taskProcess.WaitForExit(5000) -or $taskProcess.ExitCode -ne 0){throw 'The native navigation fixture did not close normally.'}
    [ordered]@{result='passed';fixture=$taskRepo;cases=$results;states=$states;native_reference_match=$true;index_head_preserved=$true}|ConvertTo-Json -Depth 4|Tee-Object -FilePath $taskResult
} catch {
    if($taskProcess -and -not $taskProcess.HasExited){Capture-Rejected 'failure.png' $taskMain}
    [ordered]@{result='failed';fixture=$taskRepo;error=$_.Exception.Message}|ConvertTo-Json|Set-Content -LiteralPath $taskResult
    throw
} finally { Stop-Rejected }
