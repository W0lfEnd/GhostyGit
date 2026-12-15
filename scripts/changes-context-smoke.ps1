$ErrorActionPreference='Stop'
$taskRoot=Split-Path -Parent $PSScriptRoot
$taskRepo=Join-Path $taskRoot ('.references/changes-context-'+[guid]::NewGuid().ToString('N'))
$taskData=$taskRepo+'-app-data'
$taskArtifacts=Join-Path $taskRoot 'artifacts/changes-context-smoke'
[IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
$taskResult=Join-Path $taskArtifacts 'result.json'
[ordered]@{result='running';fixture=$taskRepo} | ConvertTo-Json | Set-Content -LiteralPath $taskResult
& python (Join-Path $PSScriptRoot 'create-fixture.py') $taskRepo
if($LASTEXITCODE -ne 0){throw 'Cannot create the Changes menu fixture.'}
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')
function Count-Events([string]$Pattern){return [regex]::Matches((Read-RejectedLog),$Pattern).Count}
function Last-Change {
    $records=[regex]::Matches((Read-RejectedLog),'UI_CHANGE[^\r\n]*')
    if($records.Count){return $records[-1].Value}
    return ''
}
function Selection-Is([string]$Cursor,[int]$Count,[int]$Checked){
    Wait-Rejected { $record=Last-Change; $record.Contains($Cursor) -and $record.Contains("selected=$Count checked=$Checked ") }
}
function Dialog-Handle {return Find-Rejected 'Rollback Changes'}
function Wait-Dialog([int]$Count,[int]$Before){
    Wait-Rejected {
        $handle=Dialog-Handle
        $handle -ne [IntPtr]::Zero -and -not [PushSmokeInput]::IsWindowEnabled($taskMain) -and [PushSmokeInput]::GetWindow($handle,4) -eq $taskMain -and (Count-Events "ROLLBACK ready=true included=$Count ") -gt $Before
    }
    Start-Sleep -Milliseconds 150
}
function Wait-Closed {
    Wait-Rejected { (Dialog-Handle) -eq [IntPtr]::Zero -and [PushSmokeInput]::IsWindowEnabled($taskMain) }
    Start-Sleep -Milliseconds 150
}
function Open-Rollback([int]$Y,[int]$Count){
    $before=Count-Events "ROLLBACK ready=true included=$Count "
    [PushSmokeInput]::RightClick($taskMain,165,$Y)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Keys($taskMain,[int[]]@(36,40,13))
    Wait-Dialog $Count $before
}
try {
    $taskHead=Test-RejectedGit $taskRepo @('rev-parse','HEAD')
    $taskIndex=[Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index')))
    $taskMainBefore=[IO.File]::ReadAllText((Join-Path $taskRepo 'src/main.rs'))
    $taskReadmeBefore=[IO.File]::ReadAllText((Join-Path $taskRepo 'README.md'))
    $taskNotesBefore=[IO.File]::ReadAllText((Join-Path $taskRepo 'notes.txt'))
    Start-Rejected 'changes-context'
    [PushSmokeInput]::Click($taskMain,165,160)
    Selection-Is 'File("src/main.rs")' 1 2
    [PushSmokeInput]::RightClick($taskMain,165,186)
    Selection-Is 'File("README.md")' 1 2
    Capture-Rejected '01-context-selects-outside-row.png' $taskMain
    [PushSmokeInput]::Keys($taskMain,[int[]]@(27))
    [PushSmokeInput]::ClickModified($taskMain,165,160,$false,$true)
    Selection-Is 'File("src/main.rs")' 2 2
    [PushSmokeInput]::RightClick($taskMain,165,186)
    Selection-Is 'File("README.md")' 2 2
    Capture-Rejected '02-context-keeps-multiple-selection.png' $taskMain
    [PushSmokeInput]::Keys($taskMain,[int[]]@(27,32))
    Selection-Is 'File("README.md")' 2 0

    # Shift+F10 preserves the selected files and their separate commit inclusion.
    $taskBefore=Count-Events 'ROLLBACK ready=true included=2 '
    [PushSmokeInput]::Key($taskMain,121,$true)
    Start-Sleep -Milliseconds 200
    Capture-Rejected '03-keyboard-context.png' $taskMain
    [PushSmokeInput]::Keys($taskMain,[int[]]@(27,93))
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Keys($taskMain,[int[]]@(36,40,13))
    Wait-Dialog 2 $taskBefore
    Capture-Rejected '04-rollback-tree.png' (Dialog-Handle)
    # No added files: Tab skips the disabled option, then reaches Rollback and Close.
    [PushSmokeInput]::Keys((Dialog-Handle),[int[]]@(9,9,13))
    Wait-Closed
    if([Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index'))) -ne $taskIndex -or [IO.File]::ReadAllText((Join-Path $taskRepo 'README.md')) -ne $taskReadmeBefore){throw 'Close changed a file or the index.'}
    Selection-Is 'File("README.md")' 2 0

    Open-Rollback 186 2
    # Clear the root checkbox. Enter must refuse an empty inclusion set.
    [PushSmokeInput]::Keys((Dialog-Handle),[int[]]@(36,32,13))
    Wait-Rejected { (Read-RejectedLog).Contains('ROLLBACK ready=true included=0 ') }
    if((Dialog-Handle) -eq [IntPtr]::Zero){throw 'Rollback accepted an empty inclusion set.'}
    Capture-Rejected '05-empty-inclusion-disabled.png' (Dialog-Handle)
    # The last tree row is README.md. Roll back this file only.
    [PushSmokeInput]::Keys((Dialog-Handle),[int[]]@(35,32))
    Wait-Rejected { (Read-RejectedLog).Contains('ROLLBACK ready=true included=1 ') }
    Capture-Rejected '06-one-file-inclusion.png' (Dialog-Handle)
    [PushSmokeInput]::Keys((Dialog-Handle),[int[]]@(13))
    Wait-Closed
    Wait-Rejected { (Read-RejectedLog).Contains('ROLLBACK finished') }
    if((Test-RejectedGit $taskRepo @('diff','--','README.md')) -ne '' -or [IO.File]::ReadAllText((Join-Path $taskRepo 'src/main.rs')) -ne $taskMainBefore){throw 'Rollback replaced the wrong files.'}

    # Add the unversioned source through the real context menu.
    [PushSmokeInput]::Click($taskMain,62,184)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::RightClick($taskMain,165,208)
    Selection-Is 'File("src/new_file.rs")' 1 0
    Capture-Rejected '07-untracked-menu-rollback-disabled.png' $taskMain
    [PushSmokeInput]::Keys($taskMain,[int[]]@(36,40,40,40,40,13))
    Wait-Rejected { (Test-RejectedGit $taskRepo @('ls-files','--','src/new_file.rs')) -eq 'src/new_file.rs' }
    Wait-Rejected { (Read-RejectedLog).Contains('Files added to Git') }
    Wait-Rejected { (Read-RejectedLog).Contains('STATE kind=Snapshot branch="master" changes=["src/main.rs", "src/new_file.rs", "notes.txt"]') }
    Start-Sleep -Milliseconds 150
    Open-Rollback 186 1
    Capture-Rejected '08-added-file-option.png' (Dialog-Handle)
    # The enabled option comes before Rollback in the Tab order.
    [PushSmokeInput]::Keys((Dialog-Handle),[int[]]@(9,32))
    Wait-Rejected { (Read-RejectedLog).Contains('ROLLBACK ready=true included=1 delete_added=true added_enabled=true') }
    [PushSmokeInput]::Keys((Dialog-Handle),[int[]]@(9,13))
    Wait-Closed
    if(Test-Path -LiteralPath (Join-Path $taskRepo 'src/new_file.rs')){throw 'Rollback kept an explicitly deleted addition.'}
    if([IO.File]::ReadAllText((Join-Path $taskRepo 'notes.txt')) -ne $taskNotesBefore){throw 'Rollback changed an unrelated untracked file.'}

    # Reopen after an external edit. The stale confirmation must preserve new work.
    Start-Sleep -Milliseconds 200
    Open-Rollback 160 1
    [IO.File]::WriteAllText((Join-Path $taskRepo 'src/main.rs'),"// changed after confirmation`n")
    [PushSmokeInput]::Keys((Dialog-Handle),[int[]]@(13))
    Wait-Rejected { (Read-RejectedLog).Contains('ROLLBACK failed error=The selected files changed.') }
    Capture-Rejected '09-stale-confirmation.png' (Dialog-Handle)
    if([IO.File]::ReadAllText((Join-Path $taskRepo 'src/main.rs')) -ne "// changed after confirmation`n"){throw 'A stale confirmation erased new work.'}
    [PushSmokeInput]::Keys((Dialog-Handle),[int[]]@(27))
    Wait-Closed

    # Verify the menu diff action and Escape restoration after a modal error.
    [PushSmokeInput]::RightClick($taskMain,165,160)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Keys($taskMain,[int[]]@(36,40,40,13))
    Wait-Rejected { (Read-RejectedLog).Contains('changed after confirmation') }
    Capture-Rejected '10-context-diff.png' $taskMain
    [PushSmokeInput]::Keys($taskMain,[int[]]@(27))
    [PushSmokeInput]::RightClick($taskMain,165,160)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Keys($taskMain,[int[]]@(36,40,40,40,13))
    Wait-Rejected { (Read-RejectedLog).Contains('PROJECT file="src/main.rs"') }
    Capture-Rejected '11-context-source.png' $taskMain
    if((Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $taskHead){throw 'The Changes actions changed HEAD.'}
    $taskProcess.Refresh()
    $taskCpu=$taskProcess.TotalProcessorTime.TotalMilliseconds
    $taskStateCount=Count-Events 'STATE kind='
    Start-Sleep -Seconds 3
    $taskProcess.Refresh()
    if((Count-Events 'STATE kind=') -ne $taskStateCount){throw 'The idle client repeated Git reads.'}
    [ordered]@{result='passed'; fixture=$taskRepo; right_click_selection=$true; multiple_selection=$true; separate_commit_inclusion=$true; keyboard_context=$true; disabled_navigation=$true; modal_owner=$true; close_preserves_index=$true; subset_rollback=$true; add_to_vcs=$true; delete_added=$true; stale_confirmation_refused=$true; context_diff=$true; head_preserved=$true; idle_cpu_ms=$taskProcess.TotalProcessorTime.TotalMilliseconds-$taskCpu; working_set_mib=[math]::Round($taskProcess.WorkingSet64/1MB,2); private_memory_mib=[math]::Round($taskProcess.PrivateMemorySize64/1MB,2)} | ConvertTo-Json | Tee-Object -FilePath $taskResult
} catch {
    if($taskProcess -and -not $taskProcess.HasExited){Capture-Rejected 'failure.png' $taskMain; if((Dialog-Handle) -ne [IntPtr]::Zero){Capture-Rejected 'failure-dialog.png' (Dialog-Handle)}}
    [ordered]@{result='failed'; fixture=$taskRepo; error=$_.Exception.Message} | ConvertTo-Json | Set-Content -LiteralPath $taskResult
    throw
} finally {
    if($taskProcess -and -not $taskProcess.HasExited -and (Dialog-Handle) -ne [IntPtr]::Zero){[PushSmokeInput]::Keys((Dialog-Handle),[int[]]@(27)); Start-Sleep -Milliseconds 200}
    Stop-Rejected
}
