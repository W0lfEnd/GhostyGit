$ErrorActionPreference='Stop'
$taskRoot=Split-Path -Parent $PSScriptRoot
$taskFixture=Join-Path $taskRoot ('.references\delete-branch-' + [guid]::NewGuid().ToString('N'))
$taskArtifacts=Join-Path $taskRoot 'artifacts\delete-branch-smoke'
[IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
$taskResult=Join-Path $taskArtifacts 'result.json'
if(Test-Path -LiteralPath $taskResult){Remove-Item -LiteralPath $taskResult}
$taskMenu=(& python (Join-Path $PSScriptRoot 'create-menu-fixture.py') $taskFixture) | ConvertFrom-Json
if($LASTEXITCODE -ne 0){throw 'Cannot create the isolated deletion fixture.'}
$taskRepo=$taskMenu.repo
$taskData=$taskMenu.data
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')
$null=Test-RejectedGit $taskRepo @('config','branch.blocked.remote','origin')
$null=Test-RejectedGit $taskRepo @('config','branch.blocked.merge','refs/heads/main')
$null=Test-RejectedGit $taskRepo @('tag','blocked')
$taskTip=Test-RejectedGit $taskRepo @('rev-parse','refs/heads/blocked')
$taskHead=Test-RejectedGit $taskRepo @('rev-parse','HEAD')
$taskIndex=Test-RejectedGit $taskRepo @('write-tree')
$taskDirty=[IO.File]::ReadAllText((Join-Path $taskRepo 'src/main.rs'))
function Open-DeleteMenu([string] $Name) {
    [PushSmokeInput]::Click($taskMain,355,20)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Key($taskMain,65,$false,$true)
    [PushSmokeInput]::Type($taskMain,$Name)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::DirectKeys($taskMain,[int[]]@(36,13))
    Start-Sleep -Milliseconds 150
}
function Restore-Deleted([int] $X=1535,[int] $Y=906) {
    $before=[regex]::Matches((Read-RejectedLog),'FEEDBACK error=false message="Restored branch blocked\."').Count
    [PushSmokeInput]::Click($taskMain,$X,$Y)
    Wait-Rejected { (Test-Path -LiteralPath (Join-Path $taskRepo '.git/refs/heads/blocked')) -and (Test-RejectedGit $taskRepo @('rev-parse','refs/heads/blocked')) -eq $taskTip }
    Wait-Rejected { [regex]::Matches((Read-RejectedLog),'FEEDBACK error=false message="Restored branch blocked\."').Count -gt $before }
}
function Delete-Selected {
    $before=[regex]::Matches((Read-RejectedLog),'FEEDBACK error=(true|false) message="Deleted branch blocked\.').Count
    [PushSmokeInput]::DirectKeys($taskMain,[int[]]@(35,13))
    Wait-Rejected { -not (Test-Path -LiteralPath (Join-Path $taskRepo '.git/refs/heads/blocked')) -and [regex]::Matches((Read-RejectedLog),'FEEDBACK error=(true|false) message="Deleted branch blocked\.').Count -gt $before }
}
try {
    Start-Rejected 'delete-branch'
    Open-DeleteMenu 'main'
    [PushSmokeInput]::DirectKeys($taskMain,[int[]]@(35))
    Capture-Rejected '01-current-delete-disabled.png' $taskMain
    [PushSmokeInput]::DirectKeys($taskMain,[int[]]@(40))
    Wait-Rejected { (Read-RejectedLog).Contains('MENU_CURSOR settings=false cursor=0') }
    [PushSmokeInput]::DirectKeys($taskMain,[int[]]@(27,27))
    Open-DeleteMenu 'blocked'
    Capture-Rejected '02-unmerged-delete-action.png' $taskMain
    Delete-Selected
    Wait-Rejected { (Read-RejectedLog).Contains('Deleted branch blocked. Unmerged commits were discarded.') }
    if(Test-Path -LiteralPath (Join-Path $taskRepo '.git/refs/heads/blocked')){throw 'Delete retained the branch.'}
    Capture-Rejected '03-deleted-restore-action.png' $taskMain
    [PushSmokeInput]::Click($taskMain,1560,62)
    Capture-Rejected '03b-notification-restore-action.png' $taskMain
    Restore-Deleted 790 468
    if((Test-RejectedGit $taskRepo @('config','branch.blocked.remote')) -ne 'origin' -or (Test-RejectedGit $taskRepo @('config','branch.blocked.merge')) -ne 'refs/heads/main'){throw 'Restore lost the upstream.'}
    Capture-Rejected '04-restored-upstream.png' $taskMain
    Open-DeleteMenu 'blocked'
    Delete-Selected
    $null=Test-RejectedGit $taskRepo @('branch','blocked')
    [PushSmokeInput]::Click($taskMain,1535,906)
    Wait-Rejected { (Read-RejectedLog).Contains("a branch named 'blocked' already exists") }
    if((Test-RejectedGit $taskRepo @('rev-parse','refs/heads/blocked')) -ne $taskHead){throw 'Restore overwrote a reused branch name.'}
    Capture-Rejected '05-restore-collision-keeps-retry.png' $taskMain
    $null=Test-RejectedGit $taskRepo @('branch','-d','blocked')
    Restore-Deleted
    $taskLock=Join-Path $taskRepo '.git/config.lock'
    [IO.File]::WriteAllText($taskLock,'another writer')
    Open-DeleteMenu 'blocked'
    Delete-Selected
    Wait-Rejected { (Read-RejectedLog).Contains('Git reported a deletion warning:') }
    Capture-Rejected '06-partial-delete-warning.png' $taskMain
    Remove-Item -LiteralPath $taskLock
    Restore-Deleted
    if((Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $taskHead -or (Test-RejectedGit $taskRepo @('write-tree')) -ne $taskIndex -or [IO.File]::ReadAllText((Join-Path $taskRepo 'src/main.rs')) -ne $taskDirty -or (Test-RejectedGit $taskRepo @('rev-parse','refs/tags/blocked')) -ne $taskHead){throw 'Deletion changed another reference or working content.'}
    $taskProcess.Refresh()
    [ordered]@{result='passed';fixture=$taskFixture;current_delete_disabled=$true;unmerged_branch_deleted=$true;restore_tip_and_upstream=$true;notification_restore=$true;reused_name_preserved=$true;restore_can_retry=$true;partial_delete_warning=$true;head_index_dirty_tag_unchanged=$true;working_set_mib=[Math]::Round($taskProcess.WorkingSet64/1MB,2);private_mib=[Math]::Round($taskProcess.PrivateMemorySize64/1MB,2)} | ConvertTo-Json | Set-Content -LiteralPath $taskResult
    Get-Content -LiteralPath $taskResult
} finally {
    if($taskLock -and (Test-Path -LiteralPath $taskLock)){Remove-Item -LiteralPath $taskLock}
    Stop-Rejected
}
