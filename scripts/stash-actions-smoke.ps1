param([switch]$MouseOptions)
$ErrorActionPreference='Stop'
$taskRoot=Split-Path -Parent $PSScriptRoot
$taskFixture=Join-Path $taskRoot ('.references\stash-actions-'+[guid]::NewGuid().ToString('N'))
$taskArtifacts=Join-Path $taskRoot 'artifacts\stash-actions-smoke'
[IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
$taskResult=Join-Path $taskArtifacts 'result.json'
$taskMenu=(& python (Join-Path $PSScriptRoot 'create-menu-fixture.py') $taskFixture --all-refs) | ConvertFrom-Json
if($LASTEXITCODE -ne 0){throw 'Cannot create the isolated stash fixture.'}
$taskRepo=$taskMenu.repo
$taskData=$taskMenu.data
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')
$null=Test-RejectedGit $taskRepo @('stash','push','-m','Older stash')
$taskOlder=Test-RejectedGit $taskRepo @('rev-parse','refs/stash')
$taskHead=Test-RejectedGit $taskRepo @('rev-parse','HEAD')
[IO.File]::WriteAllText((Join-Path $taskRepo 'src/main.rs'),"staged source`n")
$null=Test-RejectedGit $taskRepo @('add','src/main.rs')
$taskStaged=Test-RejectedGit $taskRepo @('rev-parse',':src/main.rs')
[IO.File]::WriteAllText((Join-Path $taskRepo 'src/main.rs'),"working source`n")
[IO.File]::WriteAllText((Join-Path $taskRepo 'README.md'),"working readme`n")
[IO.File]::WriteAllText((Join-Path $taskRepo 'new [1].txt'),"untracked`n")
[IO.Directory]::CreateDirectory((Join-Path $taskRepo 'target')) | Out-Null
[IO.File]::WriteAllText((Join-Path $taskRepo 'target/ignored.txt'),"ignored`n")
$taskIndex=[Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index')))
function Stash-Entries {
    $text=Test-RejectedGit $taskRepo @('stash','list','--format=%H')
    if(-not $text){return @()}; return @($text -split "`n")
}
function Count-Event([string]$Text) {return [regex]::Matches((Read-RejectedLog),[regex]::Escape($Text)).Count}
function Wait-Root {Wait-Rejected {(Find-Rejected 'Stash') -eq [IntPtr]::Zero -and [PushSmokeInput]::IsWindowEnabled($taskMain)}; Start-Sleep -Milliseconds 200}
function Open-Create {
    [PushSmokeInput]::Click($taskMain,82,64)
    Start-Sleep -Milliseconds 200
    [PushSmokeInput]::Click($taskMain,218,104)
    Wait-Rejected {(Find-Rejected 'Stash') -ne [IntPtr]::Zero}
    $script:taskDialog=Find-Rejected 'Stash'
    if([PushSmokeInput]::IsWindowEnabled($taskMain) -or [PushSmokeInput]::GetWindow($taskDialog,4) -ne $taskMain){throw 'Stash has the wrong native owner.'}
    Start-Sleep -Milliseconds 200
}
function Open-Menu([int]$Index) {
    [PushSmokeInput]::Key($taskMain,121,$true)
    Start-Sleep -Milliseconds 180
    $keys=[Collections.Generic.List[int]]::new(); $keys.Add(36)
    for($step=0;$step -lt $Index;$step++){$keys.Add(40)}
    $keys.Add(13)
    [PushSmokeInput]::DirectKeys($taskMain,$keys.ToArray())
}
function Open-Clear {
    Open-Menu 4
    Wait-Rejected {(Find-Rejected 'Remove All Stashes?') -ne [IntPtr]::Zero}
    $script:taskDialog=Find-Rejected 'Remove All Stashes?'
}
function Wait-ConfirmationClosed([string]$Title) {Wait-Rejected {(Find-Rejected $Title) -eq [IntPtr]::Zero -and [PushSmokeInput]::IsWindowEnabled($taskMain)}; Start-Sleep -Milliseconds 200}
function Reset-AppliedFiles {
    $null=Test-RejectedGit $taskRepo @('restore','--source=HEAD','--staged','--worktree','--','.')
    if(Test-Path -LiteralPath (Join-Path $taskRepo 'new [1].txt')){[IO.File]::Delete((Join-Path $taskRepo 'new [1].txt'))}
    Start-Sleep -Milliseconds 600
}
function Saved-WorkingFiles {
    if([IO.File]::ReadAllText((Join-Path $taskRepo 'src/main.rs')) -ne "working source`n" -or [IO.File]::ReadAllText((Join-Path $taskRepo 'README.md')) -ne "working readme`n" -or [IO.File]::ReadAllText((Join-Path $taskRepo 'new [1].txt')) -ne "untracked`n"){throw 'Stash restoration lost working content.'}
}
try {
    Start-Rejected 'stash-actions'
    [PushSmokeInput]::Click($taskMain,104,182)
    Start-Sleep -Milliseconds 200
    Open-Create
    [PushSmokeInput]::Type($taskDialog,'Cancelled')
    [PushSmokeInput]::Keys($taskDialog,[int[]]@(32))
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Type($taskDialog,'Ї')
    [PushSmokeInput]::Keys($taskDialog,[int[]]@(13))
    Start-Sleep -Milliseconds 150
    if((Find-Rejected 'Stash') -eq [IntPtr]::Zero){throw 'Space or Enter submitted the message field.'}
    Capture-Rejected '01-create-cancel.png' $taskDialog
    [PushSmokeInput]::Keys($taskDialog,[int[]]@(27))
    Wait-Root
    if([Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index'))) -ne $taskIndex -or @(Stash-Entries).Count -ne 1){throw 'Create Cancel changed the index or stash list.'}
    Saved-WorkingFiles
    Open-Create
    [PushSmokeInput]::Type($taskDialog,'New stash Ї')
    if($MouseOptions){[PushSmokeInput]::Click($taskDialog,28,226); Start-Sleep -Milliseconds 180; [PushSmokeInput]::Click($taskDialog,142,226); Start-Sleep -Milliseconds 180}
    else {foreach($key in @(9,32,9,32)){[PushSmokeInput]::Keys($taskDialog,[int[]]@($key)); Start-Sleep -Milliseconds 120}}
    Capture-Rejected '02-create-options.png' $taskDialog
    [PushSmokeInput]::Key($taskDialog,13,$false,$true)
    Wait-Rejected {@(Stash-Entries).Count -eq 2 -and (Find-Rejected 'Stash') -eq [IntPtr]::Zero}
    Wait-Root
    $taskNew=Test-RejectedGit $taskRepo @('rev-parse','refs/stash')
    Wait-Rejected {(Read-RejectedLog).Contains("STASH selected=$taskNew")}
    if((Test-RejectedGit $taskRepo @('rev-parse',':src/main.rs')) -ne $taskStaged -or [IO.File]::ReadAllText((Join-Path $taskRepo 'src/main.rs')) -ne "staged source`n"){throw 'Keep index did not preserve staged content.'}
    if(Test-Path -LiteralPath (Join-Path $taskRepo 'new [1].txt')){throw 'Include untracked did not remove the saved untracked file.'}
    if((Test-RejectedGit $taskRepo @('show',"${taskNew}:README.md")) -ne 'working readme'){throw 'Stash did not include an unchecked tracked file.'}
    Capture-Rejected '03-created-stash.png' $taskMain
    Reset-AppliedFiles
    $before=Count-Event 'Local changes restored.'
    [PushSmokeInput]::Click($taskMain,110,107)
    Wait-Rejected {(Count-Event 'Local changes restored.') -gt $before}
    Saved-WorkingFiles
    if(@(Stash-Entries).Count -ne 2){throw 'Apply removed its stash.'}
    Capture-Rejected '04-apply-keeps-entry.png' $taskMain
    Reset-AppliedFiles
    [PushSmokeInput]::Click($taskMain,170,107)
    Wait-Rejected {@(Stash-Entries).Count -eq 1}
    Saved-WorkingFiles
    if((Test-RejectedGit $taskRepo @('rev-parse','refs/stash')) -ne $taskOlder){throw 'Pop removed the wrong stash.'}
    Capture-Rejected '05-pop-keeps-older-stash.png' $taskMain
    Reset-AppliedFiles
    [PushSmokeInput]::Click($taskMain,140,141)
    Start-Sleep -Milliseconds 200
    [PushSmokeInput]::Keys($taskMain,[int[]]@(46))
    $taskDropTitle='Remove Stash stash@{0}?'
    Wait-Rejected {(Find-Rejected $taskDropTitle) -ne [IntPtr]::Zero}
    $taskDialog=Find-Rejected $taskDropTitle
    Capture-Rejected '06-drop-confirmation.png' $taskDialog
    [PushSmokeInput]::Keys($taskDialog,[int[]]@(9,13))
    Wait-ConfirmationClosed $taskDropTitle
    if(@(Stash-Entries).Count -ne 1){throw 'Drop No removed a stash.'}
    [PushSmokeInput]::Keys($taskMain,[int[]]@(46))
    Wait-Rejected {(Find-Rejected $taskDropTitle) -ne [IntPtr]::Zero}
    [IO.File]::WriteAllText((Join-Path $taskRepo 'src/main.rs'),"external stash`n")
    $null=Test-RejectedGit $taskRepo @('stash','push','-m','External stash')
    $taskExternal=Test-RejectedGit $taskRepo @('rev-parse','refs/stash')
    [PushSmokeInput]::Keys((Find-Rejected $taskDropTitle),[int[]]@(13))
    Wait-Rejected {(Read-RejectedLog).Contains('The stash list changed.')}
    Wait-ConfirmationClosed $taskDropTitle
    if(@(Stash-Entries).Count -ne 2){throw 'The stale Drop removed a stash.'}
    Capture-Rejected '07-stale-drop-keeps-new-stash.png' $taskMain
    [PushSmokeInput]::Click($taskMain,140,167)
    Start-Sleep -Milliseconds 200
    Open-Menu 3
    $taskDropTitle='Remove Stash stash@{1}?'
    Wait-Rejected {(Find-Rejected $taskDropTitle) -ne [IntPtr]::Zero}
    [PushSmokeInput]::Keys((Find-Rejected $taskDropTitle),[int[]]@(13))
    Wait-Rejected {@(Stash-Entries).Count -eq 1}
    Wait-ConfirmationClosed $taskDropTitle
    if((Test-RejectedGit $taskRepo @('rev-parse','refs/stash')) -ne $taskExternal){throw 'Drop removed the newest stash instead of the selection.'}
    Capture-Rejected '08-context-drop-selected-entry.png' $taskMain
    [IO.File]::WriteAllText((Join-Path $taskRepo 'src/main.rs'),"middle stash`n")
    $null=Test-RejectedGit $taskRepo @('stash','push','-m','Middle stash')
    $null=Test-RejectedGit $taskRepo @('stash','store','-m','Duplicate external',$taskExternal)
    Start-Sleep -Milliseconds 750
    [PushSmokeInput]::Click($taskMain,140,219)
    Wait-Rejected {(Read-RejectedLog).Contains('STASH_KEY key=Some("stash@{2}")')}
    Capture-Rejected '09-select-duplicate-object.png' $taskMain
    [PushSmokeInput]::Keys($taskMain,[int[]]@(46))
    $taskDropTitle='Remove Stash stash@{2}?'
    Wait-Rejected {(Find-Rejected $taskDropTitle) -ne [IntPtr]::Zero}
    [PushSmokeInput]::Keys((Find-Rejected $taskDropTitle),[int[]]@(13))
    Wait-Rejected {@(Stash-Entries).Count -eq 2}
    Wait-ConfirmationClosed $taskDropTitle
    if((Test-RejectedGit $taskRepo @('stash','list','--format=%gs','-1')) -ne 'Duplicate external'){throw 'Dropping a duplicate object removed the wrong reflog entry.'}
    Open-Clear
    Capture-Rejected '10-clear-confirmation.png' $taskDialog
    [PushSmokeInput]::Keys($taskDialog,[int[]]@(9,13))
    Wait-ConfirmationClosed 'Remove All Stashes?'
    if(@(Stash-Entries).Count -ne 2){throw 'Clear No removed stashes.'}
    Open-Clear
    [IO.File]::WriteAllText((Join-Path $taskRepo 'src/main.rs'),"new after clear prompt`n")
    $null=Test-RejectedGit $taskRepo @('stash','push','-m','New after confirmation')
    $before=Count-Event 'The stash list changed.'
    [PushSmokeInput]::Keys($taskDialog,[int[]]@(13))
    Wait-Rejected {(Count-Event 'The stash list changed.') -gt $before}
    Wait-ConfirmationClosed 'Remove All Stashes?'
    if(@(Stash-Entries).Count -ne 3){throw 'The stale Clear removed a new stash.'}
    Capture-Rejected '11-stale-clear-refused.png' $taskMain
    Open-Clear
    [PushSmokeInput]::Keys($taskDialog,[int[]]@(13))
    Wait-Rejected {@(Stash-Entries).Count -eq 0 -and (Read-RejectedLog).Contains('All stashes removed.')}
    Wait-ConfirmationClosed 'Remove All Stashes?'
    Capture-Rejected '12-cleared-stashes.png' $taskMain
    Open-Create
    [PushSmokeInput]::Key($taskDialog,13,$false,$true)
    Wait-Rejected {(Read-RejectedLog).Contains('No local changes to save') -and (Find-Rejected 'Stash') -eq [IntPtr]::Zero}
    Wait-Root
    Capture-Rejected '13-no-local-changes.png' $taskMain
    [IO.File]::WriteAllText((Join-Path $taskRepo 'src/main.rs'),"work after branch prompt`n")
    Start-Sleep -Milliseconds 450
    Open-Create
    $null=Test-RejectedGit $taskRepo @('switch','-c','changed-branch')
    [PushSmokeInput]::Key($taskDialog,13,$false,$true)
    Wait-Rejected {(Read-RejectedLog).Contains('The current branch changed. Open Stash again') -and (Find-Rejected 'Stash') -eq [IntPtr]::Zero}
    Wait-Root
    if(@(Stash-Entries).Count -ne 0 -or [IO.File]::ReadAllText((Join-Path $taskRepo 'src/main.rs')) -ne "work after branch prompt`n"){throw 'The stale branch confirmation changed local work.'}
    Capture-Rejected '14-branch-change-refused.png' $taskMain
    if((Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $taskHead -or [IO.File]::ReadAllText((Join-Path $taskRepo 'target/ignored.txt')) -ne "ignored`n"){throw 'Stash changed HEAD or ignored content.'}
    Start-Sleep -Milliseconds 900
    $idle=Read-RejectedLog
    Start-Sleep -Milliseconds 1500
    if((Read-RejectedLog) -ne $idle){throw 'The idle Stashes view continued to refresh.'}
    $taskProcess.Refresh()
    [ordered]@{result='passed';fixture=$taskFixture;create_cancel_keeps_data=$true;keep_index=$true;include_untracked=$true;unchecked_tracked_file_included=$true;apply_and_pop=$true;drop_no=$true;stale_drop_and_clear_refused=$true;drop_selected_entry=$true;duplicate_object_identity=$true;clear_no_and_yes=$true;no_local_changes=$true;changed_branch_refused=$true;head_and_ignored_content_kept=$true;idle_refresh_loop=$false;working_set_mib=[math]::Round($taskProcess.WorkingSet64/1MB,2);private_memory_mib=[math]::Round($taskProcess.PrivateMemorySize64/1MB,2)} | ConvertTo-Json | Tee-Object -FilePath $taskResult
} catch {
    [ordered]@{result='failed';fixture=$taskFixture;error=$_.Exception.Message} | ConvertTo-Json | Set-Content -LiteralPath $taskResult
    throw
} finally { Stop-Rejected }
