$ErrorActionPreference='Stop'
$taskRoot=Split-Path -Parent $PSScriptRoot
$taskFixture=Join-Path $taskRoot ('.references\rename-branch-' + [guid]::NewGuid().ToString('N'))
$taskArtifacts=Join-Path $taskRoot 'artifacts\rename-branch-smoke'
[IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
$taskResult=Join-Path $taskArtifacts 'result.json'
if(Test-Path -LiteralPath $taskResult) { Remove-Item -LiteralPath $taskResult }
$taskMenu=(& python (Join-Path $PSScriptRoot 'create-menu-fixture.py') $taskFixture) | ConvertFrom-Json
if($LASTEXITCODE -ne 0) { throw 'Cannot create the isolated rename fixture.' }
$taskRepo=$taskMenu.repo
$taskData=$taskMenu.data
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')
$taskHead=Test-RejectedGit $taskRepo @('rev-parse','HEAD')
$taskIndex=Test-RejectedGit $taskRepo @('write-tree')
$taskDirty=[IO.File]::ReadAllText((Join-Path $taskRepo 'src\main.rs'))
function Open-Rename([string] $Name) {
    [PushSmokeInput]::Click($taskMain,355,20)
    Start-Sleep -Milliseconds 200
    [PushSmokeInput]::Key($taskMain,65,$false,$true)
    [PushSmokeInput]::Type($taskMain,$Name)
    Start-Sleep -Milliseconds 200
    [PushSmokeInput]::DirectKeys($taskMain,[int[]]@(36,13))
    Start-Sleep -Milliseconds 150
    if((Test-RejectedGit $taskRepo @('branch','--show-current')) -eq $Name){[PushSmokeInput]::DirectKeys($taskMain,[int[]]@(35,13))}else{[PushSmokeInput]::DirectKeys($taskMain,[int[]]@(35,38,13))}
    Start-Sleep -Milliseconds 150
}
function Wait-Renamed([string] $Name) {
    Wait-Rejected { (Test-RejectedGit $taskRepo @('branch','--show-current')) -eq $Name }
    Wait-Rejected { $states=[regex]::Matches((Read-RejectedLog),'STATE kind=Snapshot branch="([^"]*)"'); $states.Count -gt 0 -and $states[-1].Groups[1].Value -eq $Name }
}
try {
    Start-Rejected 'rename-branch'
    Open-Rename 'main'
    Capture-Rejected '01-current-name-selected.png' $taskMain
    [PushSmokeInput]::Type($taskMain,'blocked')
    [PushSmokeInput]::Key($taskMain,13)
    Start-Sleep -Milliseconds 200
    if((Test-RejectedGit $taskRepo @('branch','--show-current')) -ne 'main') { throw 'A duplicate name changed the current branch.' }
    Capture-Rejected '02-duplicate-name.png' $taskMain
    [PushSmokeInput]::Key($taskMain,65,$false,$true)
    [PushSmokeInput]::Type($taskMain,'renamed/ї*')
    Capture-Rejected '03-clean-name-keep-upstream.png' $taskMain
    [PushSmokeInput]::Key($taskMain,13)
    Wait-Renamed 'renamed/ї'
    if((Test-RejectedGit $taskRepo @('config','branch.renamed/ї.remote')) -ne 'origin' -or (Test-RejectedGit $taskRepo @('config','branch.renamed/ї.merge')) -ne 'refs/heads/main') { throw 'Rename lost the upstream settings.' }
    Open-Rename 'blocked'
    [PushSmokeInput]::Type($taskMain,'blocked-renamed')
    [PushSmokeInput]::Key($taskMain,13)
    Wait-Rejected { Test-Path -LiteralPath (Join-Path $taskRepo '.git/refs/heads/blocked-renamed') }
    Wait-Rejected { (Read-RejectedLog).Contains('Renamed blocked to blocked-renamed.') }
    if((Test-RejectedGit $taskRepo @('branch','--show-current')) -ne 'renamed/ї') { throw 'Rename checked out the inactive branch.' }
    Open-Rename 'renamed/ї'
    [PushSmokeInput]::Type($taskMain,'independent/ї')
    [PushSmokeInput]::Key($taskMain,9)
    Start-Sleep -Milliseconds 100
    [PushSmokeInput]::Key($taskMain,32)
    [PushSmokeInput]::Key($taskMain,9,$true)
    $taskLock=Join-Path $taskRepo '.git/config.lock'
    [IO.File]::WriteAllText($taskLock,'locked')
    [PushSmokeInput]::Key($taskMain,13)
    Wait-Rejected { (Read-RejectedLog).Contains('Git configuration is locked.') }
    Capture-Rejected '04-git-error-retains-form.png' $taskMain
    if((Test-RejectedGit $taskRepo @('branch','--show-current')) -ne 'renamed/ї') { throw 'A locked configuration changed the branch name.' }
    Remove-Item -LiteralPath $taskLock
    [PushSmokeInput]::Key($taskMain,13)
    Wait-Renamed 'independent/ї'
    $taskConfig=Test-RejectedGit $taskRepo @('config','--local','--list')
    if($taskConfig -match 'branch\.independent/ї\.(remote|merge)=') { throw 'Unset upstream retained tracking settings.' }
    Open-Rename 'independent/ї'
    Capture-Rejected '05-no-upstream-option.png' $taskMain
    [PushSmokeInput]::Type($taskMain,'cancelled')
    [PushSmokeInput]::Key($taskMain,27)
    if((Test-RejectedGit $taskRepo @('branch','--show-current')) -ne 'independent/ї' -or (Test-Path -LiteralPath (Join-Path $taskRepo '.git/refs/heads/cancelled'))) { throw 'Cancel changed the branch name.' }
    $null=Test-RejectedGit $taskRepo @('config','branch.independent/ї.description','Keep this description')
    $taskHook=Join-Path $taskRepo '.git/hooks/reference-transaction'
    $taskHookText=@'
#!/bin/sh
if [ "$1" = committed ]; then
 while read old new ref; do
  if [ "$ref" = refs/heads/independent/ї ] && [ "$new" = 0000000000000000000000000000000000000000 ]; then
   printf locked > "$(git rev-parse --path-format=absolute --git-path config.lock)"
  fi
 done
fi
exit 0
'@
    [IO.File]::WriteAllText($taskHook,($taskHookText.Replace("`r`n","`n")+"`n"),[Text.UTF8Encoding]::new($false))
    Open-Rename 'independent/ї'
    [PushSmokeInput]::Type($taskMain,'partial/ї')
    [PushSmokeInput]::Key($taskMain,13)
    Wait-Renamed 'partial/ї'
    Wait-Rejected { (Read-RejectedLog).Contains('FEEDBACK error=true message="The branch is now named partial/ї') }
    Capture-Rejected '06-partial-rename-visible-error.png' $taskMain
    Remove-Item -LiteralPath $taskLock
    if((Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $taskHead -or (Test-RejectedGit $taskRepo @('write-tree')) -ne $taskIndex -or [IO.File]::ReadAllText((Join-Path $taskRepo 'src\main.rs')) -ne $taskDirty) { throw 'Rename changed repository content.' }
    $taskProcess.Refresh()
    [ordered]@{ result='passed'; fixture=$taskFixture; selected_current_name=$true; duplicate_name_blocked=$true; name_cleanup=$true; upstream_retained=$true; inactive_branch_keeps_head=$true; git_error_keeps_form=$true; retry_renames_and_unsets_upstream=$true; cancel_keeps_branch=$true; partial_rename_shows_actual_name_and_error=$true; content_unchanged=$true; working_set_mib=[Math]::Round($taskProcess.WorkingSet64/1MB,2); private_mib=[Math]::Round($taskProcess.PrivateMemorySize64/1MB,2) } | ConvertTo-Json | Set-Content -LiteralPath $taskResult
    Get-Content -LiteralPath $taskResult
} finally {
    if($taskLock -and (Test-Path -LiteralPath $taskLock)) { Remove-Item -LiteralPath $taskLock }
    Stop-Rejected
}
