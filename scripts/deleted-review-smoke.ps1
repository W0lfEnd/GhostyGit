$ErrorActionPreference='Stop'
$taskRoot=Split-Path -Parent $PSScriptRoot
$taskFixture=Join-Path $taskRoot ('.references\deleted-review-' + [guid]::NewGuid().ToString('N'))
$taskArtifacts=Join-Path $taskRoot 'artifacts\deleted-review-smoke'
[IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
$taskResult=Join-Path $taskArtifacts 'result.json'
if(Test-Path -LiteralPath $taskResult){Remove-Item -LiteralPath $taskResult}
$taskMenu=(& python (Join-Path $PSScriptRoot 'create-menu-fixture.py') $taskFixture) | ConvertFrom-Json
if($LASTEXITCODE -ne 0){throw 'Cannot create the isolated review fixture.'}
$taskRepo=$taskMenu.repo
$taskData=$taskMenu.data
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')
$taskTip=Test-RejectedGit $taskRepo @('rev-parse','refs/heads/blocked')
$taskHead=Test-RejectedGit $taskRepo @('rev-parse','HEAD')
$taskIndex=Test-RejectedGit $taskRepo @('write-tree')
$taskDirty=[IO.File]::ReadAllText((Join-Path $taskRepo 'src/main.rs'))
$taskDiffTitle='Diff: src\main.rs'
$null=Test-RejectedGit $taskRepo @('config','branch.blocked.remote','origin')
$null=Test-RejectedGit $taskRepo @('config','branch.blocked.merge','refs/heads/main')
$taskImport=[Text.StringBuilder]::new()
for($index=0;$index -lt 2401;$index++){
    $message="Review $index"
    $parent=if($index -eq 0){$taskHead}else{":$index"}
    [void]$taskImport.Append("commit refs/heads/review-pages`nmark :$($index+1)`ncommitter Review <review@example.invalid> $([long]1700000000+$index) +0000`ndata $($message.Length)`n$message`nfrom $parent`n`n")
}
$taskImportInfo=[Diagnostics.ProcessStartInfo]::new('git')
$taskImportInfo.ArgumentList.Add('-C'); $taskImportInfo.ArgumentList.Add($taskRepo)
$taskImportInfo.ArgumentList.Add('fast-import'); $taskImportInfo.ArgumentList.Add('--quiet')
$taskImportInfo.UseShellExecute=$false; $taskImportInfo.RedirectStandardInput=$true; $taskImportInfo.RedirectStandardError=$true
$taskImporter=[Diagnostics.Process]::Start($taskImportInfo)
$taskImporter.StandardInput.Write($taskImport.ToString()); $taskImporter.StandardInput.Close()
$taskImportError=$taskImporter.StandardError.ReadToEnd(); $taskImporter.WaitForExit()
if($taskImporter.ExitCode -ne 0){throw "Cannot create the review history: $taskImportError"}
$taskImport=$null

function Delete-ReviewBranch([string] $Name) {
    [PushSmokeInput]::Click($taskMain,355,20)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Key($taskMain,65,$false,$true)
    [PushSmokeInput]::Type($taskMain,$Name)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::DirectKeys($taskMain,[int[]]@(36,13))
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::DirectKeys($taskMain,[int[]]@(35,13))
    Wait-Rejected { (Read-RejectedLog).Contains("Deleted branch $Name. Unmerged commits were discarded.") }
    Start-Sleep -Milliseconds 150
}
function Open-Review {
    [PushSmokeInput]::Click($taskMain,1435,906)
    Wait-Rejected { (Find-Rejected 'Branch Was Not Fully Merged') -ne [IntPtr]::Zero }
    $script:taskReview=Find-Rejected 'Branch Was Not Fully Merged'
    if([PushSmokeInput]::IsWindowEnabled($taskMain)){throw 'View Commits did not disable its owner.'}
    if([PushSmokeInput]::GetWindow($taskReview,4) -ne $taskMain){throw 'View Commits has the wrong native owner.'}
}
function Close-Review {
    [PushSmokeInput]::DirectKeys($taskReview,[int[]]@(27))
    Wait-Rejected { (Find-Rejected 'Branch Was Not Fully Merged') -eq [IntPtr]::Zero -and [PushSmokeInput]::IsWindowEnabled($taskMain) }
}
try {
    Start-Rejected 'deleted-review'
    $taskProcess.Refresh()
    $taskBaseline=[ordered]@{working_set_mib=[Math]::Round($taskProcess.WorkingSet64/1MB,2);private_mib=[Math]::Round($taskProcess.PrivateMemorySize64/1MB,2)}
    Delete-ReviewBranch 'blocked'
    Open-Review
    Wait-Rejected { (Read-RejectedLog) -match 'DELETED_REVIEW kind=History loaded=1 more=false' }
    Capture-Rejected '01-unmerged-dialog.png' $taskReview
    [PushSmokeInput]::DirectKeys($taskReview,[int[]]@(40))
    Wait-Rejected { (Read-RejectedLog) -match 'DELETED_REVIEW kind=Selection .*selected=Some\("Change source on blocked branch"\).*main.rs' }
    Capture-Rejected '02-selected-commit-files.png' $taskReview
    [PushSmokeInput]::DirectKeys($taskReview,[int[]]@(9))
    Wait-Rejected { (Read-RejectedLog).Contains('DELETED_FOCUS index=1') }
    [PushSmokeInput]::Key($taskReview,9,$true)
    Wait-Rejected { (Read-RejectedLog).Contains('DELETED_FOCUS index=0') }
    [PushSmokeInput]::Key($taskReview,68,$false,$true)
    Wait-Rejected { (Find-Rejected $taskDiffTitle) -ne [IntPtr]::Zero -and (Read-RejectedLog).Contains('DELETED_DIFF preview=') -and (Read-RejectedLog).Contains('other branch') }
    $taskDiff=Find-Rejected $taskDiffTitle
    if([PushSmokeInput]::IsWindowEnabled($taskReview) -or [PushSmokeInput]::GetWindow($taskDiff,4) -ne $taskReview){throw 'The diff did not attach to the review dialog.'}
    Capture-Rejected '03-commit-diff.png' $taskDiff
    [PushSmokeInput]::DirectKeys($taskDiff,[int[]]@(27))
    Wait-Rejected { (Find-Rejected $taskDiffTitle) -eq [IntPtr]::Zero -and [PushSmokeInput]::IsWindowEnabled($taskReview) }
    Close-Review
    if(Test-Path -LiteralPath (Join-Path $taskRepo '.git/refs/heads/blocked')){throw 'Cancel restored the deleted branch.'}
    Open-Review
    $null=Test-RejectedGit $taskRepo @('branch','blocked')
    [PushSmokeInput]::Click($taskReview,55,575)
    Wait-Rejected { (Read-RejectedLog) -match 'DELETED_REVIEW kind=Mutation .*error=true.*already exists' }
    if((Find-Rejected 'Branch Was Not Fully Merged') -eq [IntPtr]::Zero){throw 'A restore error closed the review.'}
    Capture-Rejected '04-restore-error-keeps-dialog.png' $taskReview
    $null=Test-RejectedGit $taskRepo @('branch','-d','blocked')
    [PushSmokeInput]::Click($taskReview,55,575)
    Wait-Rejected { (Find-Rejected 'Branch Was Not Fully Merged') -eq [IntPtr]::Zero -and (Test-RejectedGit $taskRepo @('rev-parse','refs/heads/blocked')) -eq $taskTip }
    if((Test-RejectedGit $taskRepo @('config','branch.blocked.remote')) -ne 'origin'){throw 'Review Restore lost the upstream.'}
    Delete-ReviewBranch 'review-pages'
    Open-Review
    Wait-Rejected { (Read-RejectedLog) -match 'DELETED_REVIEW kind=History loaded=200 more=true' }
    [PushSmokeInput]::DirectKeys($taskReview,[int[]]@(35))
    Wait-Rejected { (Read-RejectedLog) -match 'DELETED_REVIEW kind=Selection loaded=2401 more=false .*selected=Some\("Review 0"\)' }
    Capture-Rejected '05-oldest-page.png' $taskReview
    [PushSmokeInput]::DirectKeys($taskReview,[int[]]@(36))
    Wait-Rejected { (Read-RejectedLog) -match 'DELETED_REVIEW kind=Selection loaded=2401 more=false .*selected=Some\("Review 2400"\)' }
    Capture-Rejected '06-first-page-from-disk.png' $taskReview
    $taskPages=[regex]::Matches((Read-RejectedLog),'DELETED_REVIEW .*pages=(\d+) bytes=(\d+)')
    if(@($taskPages | Where-Object { [int]$_.Groups[1].Value -gt 8 }).Count -gt 0){throw 'The review retained too many history pages.'}
    Close-Review
    $taskInitialPages=[regex]::Matches((Read-RejectedLog),'DELETED_REVIEW kind=History loaded=200 more=true').Count
    Open-Review
    Wait-Rejected {[regex]::Matches((Read-RejectedLog),'DELETED_REVIEW kind=History loaded=200 more=true').Count -gt $taskInitialPages}
    [PushSmokeInput]::Key($taskReview,65,$false,$true)
    Wait-Rejected {(Read-RejectedLog).Contains('DELETED_SELECTION count=2401 ranges=[0..2401] changes=[]')}
    Capture-Rejected '07-all-commits-one-interval.png' $taskReview
    Close-Review
    if((Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $taskHead -or (Test-RejectedGit $taskRepo @('write-tree')) -ne $taskIndex -or [IO.File]::ReadAllText((Join-Path $taskRepo 'src/main.rs')) -ne $taskDirty){throw 'View Commits changed Git content.'}
    $taskProcess.Refresh()
    $taskImmediate=[ordered]@{working_set_mib=[Math]::Round($taskProcess.WorkingSet64/1MB,2);private_mib=[Math]::Round($taskProcess.PrivateMemorySize64/1MB,2)}
    for($taskIdle=0;$taskIdle -lt 10;$taskIdle++){if($taskProcess.HasExited){throw 'The client exited after closing View Commits.'};Start-Sleep -Milliseconds 500}
    $taskProcess.Refresh()
    [ordered]@{result='passed';fixture=$taskFixture;native_owner_modality=$true;unmerged_range=$true;selected_commit_files_and_diff=$true;tab_focus_navigation=$true;cancel_keeps_branch_deleted=$true;restore_error_keeps_dialog=$true;restore_retry_with_upstream=$true;history_commits=2401;history_pages_max=8;history_bytes_max=($taskPages | ForEach-Object {[long]$_.Groups[2].Value} | Measure-Object -Maximum).Maximum;disk_page_reloaded=$true;select_all_loads_remaining_pages=$true;select_all_uses_one_interval=$true;head_index_dirty_unchanged=$true;memory_baseline=$taskBaseline;memory_after_close=$taskImmediate;memory_after_five_seconds=[ordered]@{working_set_mib=[Math]::Round($taskProcess.WorkingSet64/1MB,2);private_mib=[Math]::Round($taskProcess.PrivateMemorySize64/1MB,2)}} | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath $taskResult
    Get-Content -LiteralPath $taskResult
} finally {
    if($taskProcess -and -not $taskProcess.HasExited){
        foreach($title in @($taskDiffTitle,'Branch Was Not Fully Merged')){ $handle=Find-Rejected $title; if($handle -ne [IntPtr]::Zero){[void][PushSmokeInput]::SendMessageW($handle,0x10,[IntPtr]::Zero,[IntPtr]::Zero)} }
    }
    Stop-Rejected
}
