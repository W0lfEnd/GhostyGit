$ErrorActionPreference='Stop'
if($env:RUSTGIT_ISOLATED_DESKTOP -ne '1'){
    & (Join-Path $PSScriptRoot 'native-desktop.ps1') -TestScript $PSCommandPath -OutputPath 'artifacts/editor-closed-native-isolated.log'
    if($LASTEXITCODE -ne 0){throw 'The isolated closed document test failed. Read artifacts/editor-closed-native-isolated.log.'}
    return
}
$taskRoot=Split-Path -Parent $PSScriptRoot
$taskRepo=Join-Path $taskRoot ('.references/editor-closed-'+[guid]::NewGuid().ToString('N'))
$taskData=$taskRepo+'-app-data'
$taskArtifacts=Join-Path $taskRoot 'artifacts/editor-closed-smoke'
[IO.Directory]::CreateDirectory($taskArtifacts)|Out-Null
$taskResult=Join-Path $taskArtifacts 'result.json'
[ordered]@{result='running';fixture=$taskRepo}|ConvertTo-Json|Set-Content -LiteralPath $taskResult
& python (Join-Path $PSScriptRoot 'create-fixture.py') $taskRepo
if($LASTEXITCODE -ne 0){throw 'Cannot create the closed document fixture.'}
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')
$oracle=Get-Content (Join-Path $taskRoot 'tests/data/save-lifecycle-oracle.json') -Raw|ConvertFrom-Json
$views=Get-Content (Join-Path $taskRoot 'tests/data/closed-view-oracle.json') -Raw|ConvertFrom-Json
$first=Join-Path $taskRepo 'src/main.rs';$second=Join-Path $taskRepo 'README.md'
function Closed-Open([int]$Id,[int]$Y){
    Start-Sleep -Milliseconds 120
    [PushSmokeInput]::Click($taskMain,165,$Y)
    Start-Sleep -Milliseconds 100
    [PushSmokeInput]::Keys($taskMain,[int[]]@(115))
    Wait-Rejected {$active=[regex]::Matches((Read-RejectedLog),'EDITOR active=(\d+) ');$active.Count -gt 0 -and [int]$active[-1].Groups[1].Value -eq $Id}
    Start-Sleep -Milliseconds 100
}
function Closed-Replace([string]$Text){
    [PushSmokeInput]::Key($taskMain,65,$false,$true)
    $parts=$Text.Split("`n")
    for($i=0;$i -lt $parts.Length;$i++){
        if($i -gt 0){[PushSmokeInput]::Keys($taskMain,[int[]]@(13))}
        [PushSmokeInput]::Type($taskMain,$parts[$i])
    }
}
function Closed-Close([int]$Id){
    $before=[regex]::Matches((Read-RejectedLog),"EDITOR cached id=$Id ").Count
    [PushSmokeInput]::Key($taskMain,115,$false,$true)
    Wait-Rejected {[regex]::Matches((Read-RejectedLog),"EDITOR cached id=$Id ").Count -gt $before}
    if((Read-RejectedLog).Contains('EDITOR confirm ')){throw 'Closing a document showed a save question.'}
}
function Closed-Save {
    $before=[regex]::Matches((Read-RejectedLog),'EDITOR_STATE id=1 ').Count
    [PushSmokeInput]::Key($taskMain,83,$false,$true)
    Wait-Rejected {[regex]::Matches((Read-RejectedLog),'EDITOR_STATE id=1 ').Count -gt $before}
    Start-Sleep -Milliseconds 120
}
try {
    [IO.File]::WriteAllText($first,"original`n")
    [IO.File]::WriteAllText($second,"original`n")
    $index=[Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index')))
    $head=Test-RejectedGit $taskRepo @('rev-parse','HEAD')
    Start-Rejected 'editor-closed'
    Closed-Open 1 160
    Closed-Replace $oracle.'edited-0'.memory
    # Keep the native forward selection, including its independent caret.
    [PushSmokeInput]::Key($taskMain,36,$false,$true)
    [PushSmokeInput]::Keys($taskMain,[int[]]@(39,39,39))
    for($i=0;$i -lt 5;$i++){[PushSmokeInput]::Key($taskMain,39,$true)}
    Closed-Close 1
    if((Read-RejectedText $first) -cne $oracle.'closed-0'.disk){throw 'Closing saved the first draft.'}
    Closed-Open 2 186
    Closed-Replace $oracle.'edited-1'.memory
    Closed-Close 2
    if((Read-RejectedText $second) -cne $oracle.'closed-1'.disk){throw 'Closing saved the second draft.'}
    Capture-Rejected '01-two-closed-drafts.png' $taskMain

    Closed-Open 1 160
    if(-not (Read-RejectedLog).Contains('EDITOR reopened id=1')){throw 'Reopening discarded the original document.'}
    if((Read-RejectedText $first) -cne $oracle.'reopened-0'.disk){throw 'Reopening wrote the first draft.'}
    Closed-Save
    Wait-Rejected {(Read-RejectedText $first) -ceq $oracle.'save-all-0'.disk -and (Read-RejectedText $second) -ceq $oracle.'save-all-1'.disk}
    $state=[regex]::Matches((Read-RejectedLog),'EDITOR_STATE id=1 caret=(\d+) selection=(\d+)\.\.(\d+)')[-1]
    $expected=$views.'reopened-0'
    if([int]$state.Groups[1].Value -ne $expected.caret -or [int]$state.Groups[2].Value -ne $expected.start -or [int]$state.Groups[3].Value -ne $expected.end){throw 'The reopened caret or selection differs from Rebased.'}
    Capture-Rejected '02-reopened-native-selection.png' $taskMain

    # History belongs to the cached document, including a clean close.
    Closed-Close 1
    Closed-Open 1 160
    for($i=0;$i -lt 5 -and (Read-RejectedText $first) -cne "original`n";$i++){
        [PushSmokeInput]::Key($taskMain,90,$false,$true);Closed-Save
    }
    Wait-Rejected {(Read-RejectedText $first) -ceq "original`n"}
    for($i=0;$i -lt 5 -and (Read-RejectedText $first) -cne $oracle.'edited-0'.memory;$i++){
        [PushSmokeInput]::Key($taskMain,89,$false,$true);Closed-Save
    }
    Wait-Rejected {(Read-RejectedText $first) -ceq $oracle.'edited-0'.memory}
    [PushSmokeInput]::Key($taskMain,35,$false,$true)
    [PushSmokeInput]::Type($taskMain,'hidden')
    Closed-Close 1
    [PushSmokeInput]::Key($taskMain,83,$false,$true)
    $saved=$oracle.'edited-0'.memory+'hidden'
    Wait-Rejected {(Read-RejectedText $first) -ceq $saved}

    Closed-Open 1 160
    [PushSmokeInput]::Key($taskMain,35,$false,$true)
    [PushSmokeInput]::Type($taskMain,' blocked exit')
    Closed-Close 1
    [IO.File]::SetAttributes($first,[IO.FileAttributes]::ReadOnly)
    [void][PushSmokeInput]::SendMessageW($taskMain,0x10,[IntPtr]::Zero,[IntPtr]::Zero)
    Wait-Rejected {(Read-RejectedLog).Contains('Cannot save src/main.rs: The file is read-only.')}
    if($taskProcess.WaitForExit(300)){throw 'A failed write closed the application.'}
    if((Read-RejectedText $first) -cne $saved){throw 'A failed close changed disk content.'}
    Capture-Rejected '03-failed-exit-retains-closed-draft.png' $taskMain
    [IO.File]::SetAttributes($first,[IO.FileAttributes]::Normal)
    [void][PushSmokeInput]::SendMessageW($taskMain,0x10,[IntPtr]::Zero,[IntPtr]::Zero)
    if(-not $taskProcess.WaitForExit(10000) -or $taskProcess.ExitCode -ne 0){throw 'Saving the closed draft did not finish application shutdown.'}
    if((Read-RejectedText $first) -cne ($saved+' blocked exit')){throw 'Shutdown lost the closed draft.'}
    if([Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index'))) -ne $index -or (Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $head){throw 'Closed documents changed HEAD or the index.'}
    [ordered]@{result='passed';fixture=$taskRepo;close_without_question=$true;closed_drafts_remain_unsaved=$true;native_caret_selection_restored=$true;cached_undo_redo=$true;save_all_includes_closed_documents=$true;failed_exit_retains_draft=$true;retry_exit_saves_all=$true;index_head_preserved=$true}|ConvertTo-Json|Tee-Object -FilePath $taskResult
} catch {
    if($taskProcess -and -not $taskProcess.HasExited){Capture-Rejected 'failure.png' $taskMain}
    [ordered]@{result='failed';fixture=$taskRepo;error=$_.Exception.Message}|ConvertTo-Json|Set-Content -LiteralPath $taskResult
    throw
} finally {
    if(Test-Path $first){[IO.File]::SetAttributes($first,[IO.FileAttributes]::Normal)}
    Stop-Rejected
}
