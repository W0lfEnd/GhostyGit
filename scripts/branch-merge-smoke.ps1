$ErrorActionPreference='Stop'
$taskRoot=Split-Path -Parent $PSScriptRoot
$taskFixture=Join-Path $taskRoot ('.references\branch-merge-' + [guid]::NewGuid().ToString('N'))
$taskArtifacts=Join-Path $taskRoot 'artifacts\branch-merge-smoke'
[IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
$taskResult=Join-Path $taskArtifacts 'result.json'
if(Test-Path -LiteralPath $taskResult){Remove-Item -LiteralPath $taskResult}
$taskMenu=(& python (Join-Path $PSScriptRoot 'create-menu-fixture.py') $taskFixture) | ConvertFrom-Json
if($LASTEXITCODE -ne 0){throw 'Cannot create the isolated merge fixture.'}
$taskRepo=$taskMenu.repo
$taskData=$taskMenu.data
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')
$taskFile=Join-Path $taskRepo 'merge-demo.txt'
$taskMiddle="middle`n" * 12
$taskBase="top`n${taskMiddle}bottom`n"
[IO.File]::WriteAllText($taskFile,$taskBase)
$null=Test-RejectedGit $taskRepo @('add','--','merge-demo.txt')
$null=Test-RejectedGit $taskRepo @('commit','-m','Merge base')
$taskBaseHead=Test-RejectedGit $taskRepo @('rev-parse','HEAD')
foreach($name in @('fast-feature','smart-feature','conflict-feature','untracked-feature')){
    $null=Test-RejectedGit $taskRepo @('switch','-c',$name,$taskBaseHead)
    switch($name){
        'fast-feature' { [IO.File]::WriteAllText((Join-Path $taskRepo 'feature.txt'),"feature`n"); $path='feature.txt' }
        'smart-feature' { [IO.File]::WriteAllText($taskFile,"top`n${taskMiddle}smart bottom`n"); $path='merge-demo.txt' }
        'conflict-feature' { [IO.File]::WriteAllText($taskFile,"top`n${taskMiddle}conflict bottom`n"); $path='merge-demo.txt' }
        'untracked-feature' { [IO.File]::WriteAllText((Join-Path $taskRepo 'new.txt'),"tracked incoming`n"); $path='new.txt' }
    }
    $null=Test-RejectedGit $taskRepo @('add','--',$path)
    $null=Test-RejectedGit $taskRepo @('commit','-m',$name)
    $null=Test-RejectedGit $taskRepo @('switch','main')
}
$taskFastTip=Test-RejectedGit $taskRepo @('rev-parse','fast-feature')
$null=Test-RejectedGit $taskRepo @('stash','push','-m','Existing user stash')
$taskStash=Test-RejectedGit $taskRepo @('rev-parse','refs/stash')
$null=Test-RejectedGit $taskRepo @('stash','apply',$taskStash)
$taskDirty=[IO.File]::ReadAllText((Join-Path $taskRepo 'src/main.rs'))
$taskHook=Join-Path $taskRepo '.git/hooks/pre-commit'
function Open-Merge([string]$Name){
    [PushSmokeInput]::Click($taskMain,355,20)
    Start-Sleep -Milliseconds 180
    [PushSmokeInput]::Key($taskMain,65,$false,$true)
    [PushSmokeInput]::Type($taskMain,$Name)
    Start-Sleep -Milliseconds 180
    [PushSmokeInput]::DirectKeys($taskMain,[int[]]@(36,13))
    Start-Sleep -Milliseconds 180
    [PushSmokeInput]::DirectKeys($taskMain,[int[]]@(36,40,40,40,13))
}
function Latest-Feedback {
    $events=[regex]::Matches((Read-RejectedLog),'FEEDBACK error=(true|false) message="([^\r\n]*)')
    if($events.Count -gt 0){return $events[-1].Groups[2].Value}
    return ''
}
function Wait-Merge([string]$Name){
    Wait-Rejected { (Latest-Feedback).StartsWith("Merged $Name into main.") }
    Wait-Rejected { -not (Test-Path -LiteralPath (Join-Path $taskRepo '.git/MERGE_HEAD')) }
    Start-Sleep -Milliseconds 250
}
function Await-Smart {
    Wait-Rejected { (Find-Rejected 'Git Merge Problem') -ne [IntPtr]::Zero }
    $script:taskSmart=Find-Rejected 'Git Merge Problem'
    if([PushSmokeInput]::IsWindowEnabled($taskMain)){throw 'Smart Merge did not disable its owner.'}
    if([PushSmokeInput]::GetWindow($taskSmart,4) -ne $taskMain){throw 'Smart Merge has the wrong owner.'}
    Capture-Rejected 'smart-merge-ready.png' $taskSmart
}
function Check-Local([string]$Bottom){
    if([IO.File]::ReadAllText($taskFile) -ne "working top`n${taskMiddle}$Bottom`n"){throw 'Merge lost the working version.'}
    if((Test-RejectedGit $taskRepo @('show',':merge-demo.txt')) -ne "staged top`n${taskMiddle}$Bottom"){throw 'Merge lost the staged version.'}
    if([IO.File]::ReadAllText((Join-Path $taskRepo 'src/main.rs')) -ne $taskDirty){throw 'Merge lost another local file.'}
    if((Test-RejectedGit $taskRepo @('rev-parse','refs/stash')) -ne $taskStash){throw 'Merge changed the existing user stash.'}
}
try {
    Start-Rejected 'branch-merge'
    Open-Merge 'fast-feature'
    Wait-Merge 'fast-feature'
    if((Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $taskFastTip){throw 'Fast-forward did not select the source tip.'}
    if([IO.File]::ReadAllText((Join-Path $taskRepo 'src/main.rs')) -ne $taskDirty){throw 'Fast-forward lost a local change.'}
    [PushSmokeInput]::Click($taskMain,1560,62)
    Capture-Rejected '01-merge-delete-notification.png' $taskMain
    [PushSmokeInput]::Click($taskMain,790,468)
    Wait-Rejected { -not (Test-Path -LiteralPath (Join-Path $taskRepo '.git/refs/heads/fast-feature')) }
    Wait-Rejected { (Latest-Feedback).StartsWith('Deleted branch fast-feature.') }
    [PushSmokeInput]::Click($taskMain,1535,906)
    Wait-Rejected { (Latest-Feedback).StartsWith('Restored branch fast-feature.') }
    if((Test-RejectedGit $taskRepo @('rev-parse','fast-feature')) -ne $taskFastTip -or (Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $taskFastTip){throw 'The post-merge Restore changed a reference tip.'}
    $taskCollisionIndex=Test-RejectedGit $taskRepo @('write-tree')
    [IO.File]::WriteAllText((Join-Path $taskRepo 'new.txt'),"untracked user data`n")
    Start-Sleep -Milliseconds 700
    Open-Merge 'untracked-feature'
    Wait-Rejected { (Latest-Feedback).Contains('untracked working tree files') }
    if((Find-Rejected 'Git Merge Problem') -ne [IntPtr]::Zero -or (Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $taskFastTip -or (Test-RejectedGit $taskRepo @('write-tree')) -ne $taskCollisionIndex -or [IO.File]::ReadAllText((Join-Path $taskRepo 'new.txt')) -ne "untracked user data`n"){throw 'An untracked collision changed local data.'}
    if([IO.File]::ReadAllText((Join-Path $taskRepo 'src/main.rs')) -ne $taskDirty -or (Test-RejectedGit $taskRepo @('rev-parse','refs/stash')) -ne $taskStash){throw 'An untracked collision changed local work or the existing stash.'}
    Capture-Rejected '02-untracked-collision.png' $taskMain
    Remove-Item -LiteralPath (Join-Path $taskRepo 'new.txt')
    [IO.File]::WriteAllText($taskFile,"staged top`n${taskMiddle}bottom`n")
    $null=Test-RejectedGit $taskRepo @('add','--','merge-demo.txt')
    [IO.File]::WriteAllText($taskFile,"working top`n${taskMiddle}bottom`n")
    $taskIndex=Test-RejectedGit $taskRepo @('write-tree')
    Start-Sleep -Milliseconds 700
    Open-Merge 'smart-feature'
    Await-Smart
    Capture-Rejected '02-smart-merge-cancel.png' $taskSmart
    [PushSmokeInput]::DirectKeys($taskSmart,[int[]]@(27))
    Wait-Rejected { (Find-Rejected 'Git Merge Problem') -eq [IntPtr]::Zero -and [PushSmokeInput]::IsWindowEnabled($taskMain) }
    if((Test-RejectedGit $taskRepo @('write-tree')) -ne $taskIndex -or (Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $taskFastTip){throw 'Cancel changed HEAD or the index.'}
    Check-Local 'bottom'
    Open-Merge 'smart-feature'
    Await-Smart
    [PushSmokeInput]::DirectKeys($taskSmart,[int[]]@(13))
    Wait-Merge 'smart-feature'
    Check-Local 'smart bottom'
    $taskSmartHead=Test-RejectedGit $taskRepo @('rev-parse','HEAD')
    if((Test-RejectedGit $taskRepo @('rev-parse','HEAD^1')) -ne $taskFastTip -or (Test-RejectedGit $taskRepo @('rev-parse','HEAD^2')) -ne (Test-RejectedGit $taskRepo @('rev-parse','smart-feature'))){throw 'Smart Merge has the wrong parents.'}
    Capture-Rejected '03-smart-merge-restored-index.png' $taskMain
    Open-Merge 'conflict-feature'
    Await-Smart
    [PushSmokeInput]::DirectKeys($taskSmart,[int[]]@(13))
    Wait-Rejected { (Find-Rejected 'Conflicts') -ne [IntPtr]::Zero }
    $taskConflicts=Find-Rejected 'Conflicts'
    if([PushSmokeInput]::IsWindowEnabled($taskMain) -or [PushSmokeInput]::GetWindow($taskConflicts,4) -ne $taskMain){throw 'The merge conflict dialog has the wrong owner.'}
    Capture-Rejected '04-merge-conflicts.png' $taskConflicts
    [IO.File]::WriteAllText($taskHook,"#!/bin/sh`nprintf failed > .git/merge-hook-ran`necho merge-hook-blocked >&2`nexit 1`n",[Text.UTF8Encoding]::new($false))
    [PushSmokeInput]::Click($taskConflicts,130,91)
    [PushSmokeInput]::Click($taskConflicts,690,98)
    Wait-Rejected { Test-Path -LiteralPath (Join-Path $taskRepo '.git/merge-hook-ran') }
    Start-Sleep -Milliseconds 400
    if(-not (Test-Path -LiteralPath (Join-Path $taskRepo '.git/MERGE_HEAD')) -or (Find-Rejected 'Conflicts') -eq [IntPtr]::Zero){throw 'A failed commit hook lost the pending merge.'}
    Capture-Rejected '05-merge-hook-retry.png' $taskConflicts
    Remove-Item -LiteralPath $taskHook
    [PushSmokeInput]::Click($taskConflicts,650,407)
    Wait-Merge 'conflict-feature'
    Wait-Rejected { (Find-Rejected 'Conflicts') -eq [IntPtr]::Zero -and [PushSmokeInput]::IsWindowEnabled($taskMain) }
    Check-Local 'conflict bottom'
    if((Test-RejectedGit $taskRepo @('rev-parse','HEAD^1')) -ne $taskSmartHead -or (Test-RejectedGit $taskRepo @('rev-parse','HEAD^2')) -ne (Test-RejectedGit $taskRepo @('rev-parse','conflict-feature'))){throw 'The resolved merge has the wrong parents.'}
    Capture-Rejected '06-conflict-merge-restored-index.png' $taskMain
    Start-Sleep -Seconds 5
    $taskProcess.Refresh()
    [ordered]@{result='passed';fixture=$taskFixture;fast_forward=$true;post_merge_delete_and_restore=$true;smart_modal_owner=$true;cancel_keeps_head_index_and_work=$true;smart_merge_restores_staged_and_working_versions=$true;existing_stash_retained=$true;conflicts_open_automatically=$true;commit_hook_failure_keeps_retry=$true;resolved_merge_has_correct_parents=$true;untracked_collision_keeps_local_data=$true;working_set_mib=[Math]::Round($taskProcess.WorkingSet64/1MB,2);private_mib=[Math]::Round($taskProcess.PrivateMemorySize64/1MB,2)} | ConvertTo-Json | Set-Content -LiteralPath $taskResult
    Get-Content -LiteralPath $taskResult
} finally {
    if(Test-Path -LiteralPath $taskHook){Remove-Item -LiteralPath $taskHook}
    if($taskProcess -and -not $taskProcess.HasExited){
        foreach($title in @('Git Merge Problem','Conflicts')){
            $handle=Find-Rejected $title
            if($handle -ne [IntPtr]::Zero){[void][PushSmokeInput]::SendMessageW($handle,0x10,[IntPtr]::Zero,[IntPtr]::Zero)}
        }
    }
    Stop-Rejected
}
