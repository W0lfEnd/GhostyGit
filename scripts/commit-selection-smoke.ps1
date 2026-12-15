$ErrorActionPreference='Stop'
$taskRoot=Split-Path -Parent $PSScriptRoot
$taskFixture=Join-Path $taskRoot ('.references\commit-selection-'+[guid]::NewGuid().ToString('N'))
$taskArtifacts=Join-Path $taskRoot 'artifacts\commit-selection-smoke'
[IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
$taskResult=Join-Path $taskArtifacts 'result.json'
if(Test-Path -LiteralPath $taskResult){Remove-Item -LiteralPath $taskResult}
$taskMenu=(& python (Join-Path $PSScriptRoot 'create-menu-fixture.py') $taskFixture) | ConvertFrom-Json
if($LASTEXITCODE -ne 0){throw 'Cannot create the isolated selection fixture.'}
$taskRepo=$taskMenu.repo
$taskData=$taskMenu.data
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')
function Commit-SelectionFixture([string] $Message){$null=Test-RejectedGit $taskRepo @('commit','-m',$Message)}
[IO.File]::WriteAllText((Join-Path $taskRepo 'old.txt'),"original`n")
[IO.File]::WriteAllText((Join-Path $taskRepo 'replace.txt'),"old replacement`n")
$null=Test-RejectedGit $taskRepo @('add','old.txt','replace.txt'); Commit-SelectionFixture 'Selection base'
$null=Test-RejectedGit $taskRepo @('switch','-c','multi-select')
$null=Test-RejectedGit $taskRepo @('mv','old.txt','renamed.txt'); Commit-SelectionFixture 'First rename'
[IO.File]::WriteAllText((Join-Path $taskRepo 'noise.txt'),"unselected noise`n")
$null=Test-RejectedGit $taskRepo @('add','noise.txt'); Commit-SelectionFixture 'Noise'
[IO.File]::WriteAllText((Join-Path $taskRepo 'renamed.txt'),"final`n")
[IO.File]::WriteAllText((Join-Path $taskRepo 'temporary.txt'),"temporary`n")
$null=Test-RejectedGit $taskRepo @('add','renamed.txt','temporary.txt'); Commit-SelectionFixture 'Edit and temporary'
$null=Test-RejectedGit $taskRepo @('rm','temporary.txt','replace.txt'); Commit-SelectionFixture 'Delete files'
[IO.File]::WriteAllText((Join-Path $taskRepo 'replace.txt'),"replacement`n")
$null=Test-RejectedGit $taskRepo @('add','replace.txt'); Commit-SelectionFixture 'Replacement'
$null=Test-RejectedGit $taskRepo @('mv','renamed.txt','last.txt'); Commit-SelectionFixture 'Last rename'
$null=Test-RejectedGit $taskRepo @('switch','main')
$taskHead=Test-RejectedGit $taskRepo @('rev-parse','HEAD')
$taskIndex=Test-RejectedGit $taskRepo @('write-tree')
$taskObjects=Test-RejectedGit $taskRepo @('count-objects','-v')
$taskDirty=[IO.File]::ReadAllText((Join-Path $taskRepo 'src/main.rs'))
function Selection-Lines {return [regex]::Matches((Read-RejectedLog),'DELETED_SELECTION count=(\d+) ranges=([^\r\n]*)')}
function Wait-Selection([int] $Before,[int] $Count,[string] $Ranges) {
    Wait-Rejected {$lines=Selection-Lines; $lines.Count -gt $Before -and $lines[-1].Groups[1].Value -eq "$Count" -and $lines[-1].Groups[2].Value.StartsWith($Ranges)}
}
function Select-Row([int] $Row,[bool] $Shift=$false,[bool] $Control=$false,[int] $Count=1,[string] $Ranges='') {
    $before=(Selection-Lines).Count
    [PushSmokeInput]::ClickModified($taskReview,200,(136+24*$Row),$Shift,$Control)
    Wait-Selection $before $Count $Ranges
}
function Open-SelectedDiff([string] $Title,[string] $Contains) {
    $before=[regex]::Matches((Read-RejectedLog),'DELETED_DIFF preview=').Count
    [PushSmokeInput]::Key($taskReview,68,$false,$true)
    Wait-Rejected {
        $previews=[regex]::Matches((Read-RejectedLog),'DELETED_DIFF preview=([^\r\n]*)')
        (Find-Rejected $Title) -ne [IntPtr]::Zero -and $previews.Count -gt $before -and $previews[-1].Groups[1].Value.Contains($Contains)
    }
    $script:taskDiff=Find-Rejected $Title
}
function Close-SelectedDiff([string] $Title) {
    [PushSmokeInput]::DirectKeys($taskDiff,[int[]]@(27))
    Wait-Rejected {(Find-Rejected $Title) -eq [IntPtr]::Zero -and [PushSmokeInput]::IsWindowEnabled($taskReview)}
}
try {
    Start-Rejected 'commit-selection'
    [PushSmokeInput]::Click($taskMain,355,20); Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Key($taskMain,65,$false,$true); [PushSmokeInput]::Type($taskMain,'multi-select'); Start-Sleep -Milliseconds 150
    [PushSmokeInput]::DirectKeys($taskMain,[int[]]@(36,13)); Start-Sleep -Milliseconds 150
    [PushSmokeInput]::DirectKeys($taskMain,[int[]]@(35,13))
    Wait-Rejected {(Read-RejectedLog).Contains('Deleted branch multi-select. Unmerged commits were discarded.')}
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Click($taskMain,1435,906)
    Wait-Rejected {(Find-Rejected 'Branch Was Not Fully Merged') -ne [IntPtr]::Zero -and (Read-RejectedLog).Contains('DELETED_REVIEW kind=History loaded=6 more=false')}
    $taskReview=Find-Rejected 'Branch Was Not Fully Merged'
    Select-Row 0 $false $false 1 '[0..1]'
    Select-Row 5 $false $true 2 '[0..1, 5..6]'
    $taskSelection=(Selection-Lines)[-1].Value
    if(-not $taskSelection.Contains('last.txt') -or $taskSelection.Contains('noise.txt') -or $taskSelection.Contains('temporary.txt')){throw 'Disjoint selection included an unselected file.'}
    Capture-Rejected '01-control-selects-disjoint-commits.png' $taskReview
    Open-SelectedDiff 'Diff: last.txt' '-original'
    $taskPreview=([regex]::Matches((Read-RejectedLog),'DELETED_DIFF preview=([^\r\n]*)'))[-1].Value
    if(-not $taskPreview.Contains('+final')){throw 'The composed rename diff lost the final revision.'}
    Capture-Rejected '02-composed-rename-diff.png' $taskDiff
    Close-SelectedDiff 'Diff: last.txt'
    Select-Row 0 $true $false 6 '[0..6]'
    $taskSelection=(Selection-Lines)[-1].Value
    if($taskSelection.Contains('temporary.txt') -or -not $taskSelection.Contains('("replace.txt", ''A'')') -or -not $taskSelection.Contains('("replace.txt", ''D'')')){throw 'The composed changes did not retain source deletion semantics.'}
    Capture-Rejected '03-shift-selects-all-and-cancels-temporary-file.png' $taskReview
    [PushSmokeInput]::Click($taskReview,800,208)
    Open-SelectedDiff 'Diff: replace.txt' '-old replacement'
    Capture-Rejected '04-deleted-revision-diff.png' $taskDiff
    Close-SelectedDiff 'Diff: replace.txt'
    [PushSmokeInput]::Click($taskReview,800,184)
    Open-SelectedDiff 'Diff: replace.txt' '+replacement'
    Capture-Rejected '05-added-revision-diff.png' $taskDiff
    Close-SelectedDiff 'Diff: replace.txt'
    Select-Row 0 $false $false 1 '[0..1]'
    $before=(Selection-Lines).Count
    [PushSmokeInput]::Key($taskReview,40,$true)
    Wait-Selection $before 2 '[0..2]'
    Select-Row 5 $true $false 6 '[0..6]'
    Select-Row 2 $false $true 5 '[0..2, 3..6]'
    Select-Row 4 $true $true 3 '[0..2, 5..6]'
    Capture-Rejected '06-control-shift-removes-anchor-range.png' $taskReview
    [PushSmokeInput]::Key($taskReview,40,$false,$true)
    $before=(Selection-Lines).Count
    [PushSmokeInput]::Key($taskReview,32,$false,$true)
    Wait-Selection $before 2 '[0..2]'
    $before=(Selection-Lines).Count
    [PushSmokeInput]::Key($taskReview,65,$false,$true)
    Wait-Selection $before 6 '[0..6]'
    Capture-Rejected '07-control-a-keeps-one-selection-interval.png' $taskReview
    [PushSmokeInput]::DirectKeys($taskReview,[int[]]@(27))
    Wait-Rejected {(Find-Rejected 'Branch Was Not Fully Merged') -eq [IntPtr]::Zero -and [PushSmokeInput]::IsWindowEnabled($taskMain)}
    if((Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $taskHead -or (Test-RejectedGit $taskRepo @('write-tree')) -ne $taskIndex -or (Test-RejectedGit $taskRepo @('count-objects','-v')) -ne $taskObjects -or [IO.File]::ReadAllText((Join-Path $taskRepo 'src/main.rs')) -ne $taskDirty){throw 'Selected commit inspection changed Git content.'}
    $taskProcess.Refresh()
    $taskImmediate=[ordered]@{working_set_mib=[Math]::Round($taskProcess.WorkingSet64/1MB,2);private_mib=[Math]::Round($taskProcess.PrivateMemorySize64/1MB,2)}
    for($taskIdle=0;$taskIdle -lt 10;$taskIdle++){if($taskProcess.HasExited){throw 'The client exited after closing the selection dialog.'};Start-Sleep -Milliseconds 500}
    $taskProcess.Refresh()
    [ordered]@{result='passed';fixture=$taskFixture;control_click_disjoint_selection=$true;shift_range_selection=$true;shift_keyboard_selection=$true;control_shift_anchor_removal=$true;control_arrow_moves_lead=$true;control_space_toggles_lead=$true;control_a_uses_one_interval=$true;rename_chain_diff=$true;temporary_add_delete_cancelled=$true;separate_added_and_deleted_revisions=$true;head_index_objects_dirty_unchanged=$true;memory_after_close=$taskImmediate;memory_after_five_seconds=[ordered]@{working_set_mib=[Math]::Round($taskProcess.WorkingSet64/1MB,2);private_mib=[Math]::Round($taskProcess.PrivateMemorySize64/1MB,2)}} | ConvertTo-Json -Depth 3 | Set-Content -LiteralPath $taskResult
    Get-Content -LiteralPath $taskResult
} finally {
    if($taskProcess -and -not $taskProcess.HasExited){foreach($title in @('Diff: last.txt','Diff: replace.txt','Branch Was Not Fully Merged')){$handle=Find-Rejected $title;if($handle -ne [IntPtr]::Zero){[void][PushSmokeInput]::SendMessageW($handle,0x10,[IntPtr]::Zero,[IntPtr]::Zero)}}}
    Stop-Rejected
}
