$ErrorActionPreference = 'Stop'
$taskRoot = Split-Path -Parent $PSScriptRoot
$taskFixture = Join-Path $taskRoot ('.references\rebase-warning-smoke-' + [guid]::NewGuid().ToString('N'))
$taskArtifacts = Join-Path $taskRoot 'artifacts\rebase-warning-smoke'
[System.IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
$taskResult = Join-Path $taskArtifacts 'result.json'
[ordered]@{ result='running'; fixture=$taskFixture } | ConvertTo-Json | Set-Content -LiteralPath $taskResult
$taskRepo = & python (Join-Path $PSScriptRoot 'create-rejection-fixture.py') $taskFixture
if ($LASTEXITCODE -ne 0) { throw 'Cannot create the isolated rebase warning fixture.' }
$taskWriter = Join-Path $taskFixture 'writer'
$taskRemote = Join-Path $taskFixture 'remote.git'
$taskData = Join-Path $taskFixture 'data'
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')
$taskMemory = [System.Collections.Generic.List[object]]::new()
function Record-RebaseMemory([string] $Stage) {
    $taskProcess.Refresh()
    $taskMemory.Add([ordered]@{ stage=$Stage; working_set_mib=[math]::Round($taskProcess.WorkingSet64/1MB,2); private_memory_mib=[math]::Round($taskProcess.PrivateMemorySize64/1MB,2) })
}
function Await-RebaseWarning([string] $Title) {
    Wait-Rejected { (Find-Rejected $Title) -ne [IntPtr]::Zero }
    $script:taskWarning = Find-Rejected $Title
    if ([PushSmokeInput]::IsWindowEnabled($taskMain)) { throw 'The rebase warning did not disable its owner.' }
    if ([PushSmokeInput]::GetWindow($taskWarning,4) -ne $taskMain) { throw 'The rebase warning has the wrong native owner.' }
}
function Saved-RebasePreferences {
    $file=Get-ChildItem -LiteralPath (Join-Path $taskData 'projects') -Filter '*.json' | Select-Object -First 1
    return (Get-Content -LiteralPath $file.FullName -Raw | ConvertFrom-Json).push
}
try {
    $null=Test-RejectedGit $taskRepo @('push','origin','HEAD:master')
    $taskPublished=Test-RejectedGit $taskRepo @('rev-parse','HEAD')
    [System.IO.File]::WriteAllText((Join-Path $taskRepo 'README.md'),"staged`n")
    $null=Test-RejectedGit $taskRepo @('add','README.md')
    [System.IO.File]::WriteAllText((Join-Path $taskRepo 'README.md'),"working`n")
    $taskIndex=[Convert]::ToBase64String([System.IO.File]::ReadAllBytes((Join-Path $taskRepo '.git\index')))
    Start-Rejected 'warnings'
    Record-RebaseMemory 'start'
    Push-Rejected
    Await-Rejection
    Capture-Rejected '01-before-rebase-choice.png' $taskDialog
    [PushSmokeInput]::Click($taskDialog,28,184)
    [PushSmokeInput]::Click($taskDialog,507,246)
    Await-RebaseWarning 'Rebasing Published Commit'
    Capture-Rejected '02-published-warning.png' $taskWarning
    [PushSmokeInput]::Key($taskWarning,13)
    Wait-Rejected { (Find-Rejected 'Rebasing Published Commit') -eq [IntPtr]::Zero -and [PushSmokeInput]::IsWindowEnabled($taskMain) }
    if ((Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $taskPublished) { throw 'The default action rebased the published commit.' }
    if ([Convert]::ToBase64String([System.IO.File]::ReadAllBytes((Join-Path $taskRepo '.git\index'))) -ne $taskIndex) { throw 'Cancel changed the index.' }
    if (([System.IO.File]::ReadAllText((Join-Path $taskRepo 'README.md'))) -ne "working`n") { throw 'Cancel changed working content.' }
    Record-RebaseMemory 'published-cancelled'

    Push-Rejected
    Await-RebaseWarning 'Rebasing Published Commit'
    if ((Find-Rejected 'Push Rejected') -ne [IntPtr]::Zero) { throw 'Automatic update reopened the initial rejection dialog.' }
    Capture-Rejected '03-silent-update-still-warns.png' $taskWarning
    [PushSmokeInput]::Key($taskWarning,9)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Key($taskWarning,32)
    Wait-Pushed
    if ((Test-RejectedGit $taskRemote @('rev-parse','refs/heads/master')) -ne $taskPublished) { throw 'Rebase changed the protected branch.' }
    if ((Test-RejectedGit $taskRepo @('show',':README.md')) -ne 'staged') { throw 'Rebase lost staged content.' }
    if (([System.IO.File]::ReadAllText((Join-Path $taskRepo 'README.md'))) -ne "working`n") { throw 'Rebase lost working content.' }
    Capture-Rejected '04-approved-published-rebase.png' $taskMain
    Record-RebaseMemory 'published-rebased'
    $null=Test-RejectedGit $taskRepo @('restore','--staged','--worktree','README.md')

    Advance-Rejected 'merge'
    $null=Test-RejectedGit $taskRepo @('switch','-c','conflict-side')
    [System.IO.File]::WriteAllText((Join-Path $taskRepo 'README.md'),"side`n")
    $null=Test-RejectedGit $taskRepo @('commit','-am','Side change')
    $null=Test-RejectedGit $taskRepo @('switch','main')
    [System.IO.File]::WriteAllText((Join-Path $taskRepo 'README.md'),"main`n")
    $null=Test-RejectedGit $taskRepo @('commit','-am','Main change')
    $taskMergeOutput=& git -C $taskRepo merge conflict-side
    if ($LASTEXITCODE -eq 0) { throw 'The conflict fixture did not create a conflict.' }
    [System.IO.File]::WriteAllText((Join-Path $taskRepo 'README.md'),"resolved merge`n")
    $null=Test-RejectedGit $taskRepo @('add','README.md')
    $null=Test-RejectedGit $taskRepo @('commit','-m','Resolved merge')
    $taskMerge=Test-RejectedGit $taskRepo @('rev-parse','HEAD')
    Start-Sleep -Milliseconds 700
    Push-Rejected
    Await-RebaseWarning 'Rebasing Merge Commits'
    Capture-Rejected '05-merge-warning.png' $taskWarning
    [PushSmokeInput]::Key($taskWarning,27)
    Wait-Rejected { (Find-Rejected 'Rebasing Merge Commits') -eq [IntPtr]::Zero }
    if ((Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $taskMerge) { throw 'Cancel changed the merge commit.' }
    Push-Rejected
    Await-RebaseWarning 'Rebasing Merge Commits'
    Capture-Rejected '06-merge-instead.png' $taskWarning
    [PushSmokeInput]::Key($taskWarning,9,$true)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Key($taskWarning,32)
    Wait-Pushed
    $null=Test-RejectedGit $taskRepo @('merge-base','--is-ancestor',$taskMerge,'HEAD')
    $taskSaved=Saved-RebasePreferences
    if (-not $taskSaved.auto_update -or $taskSaved.update_method -ne 'Rebase') { throw 'The temporary Merge choice overwrote the saved update method.' }
    Capture-Rejected '07-merge-history-preserved.png' $taskMain
    Record-RebaseMemory 'merged-instead'

    Advance-Rejected 'ordinary'
    $null=Test-RejectedGit $taskRepo @('switch','-c','ordinary-side')
    [System.IO.File]::WriteAllText((Join-Path $taskRepo 'ordinary-side.txt'),"ordinary merge`n")
    $null=Test-RejectedGit $taskRepo @('add','ordinary-side.txt')
    $null=Test-RejectedGit $taskRepo @('commit','-m','Ordinary side change')
    $null=Test-RejectedGit $taskRepo @('switch','main')
    $null=Test-RejectedGit $taskRepo @('merge','--no-ff','ordinary-side','-m','Ordinary merge')
    Start-Sleep -Milliseconds 700
    Push-Rejected
    Wait-Pushed
    if ((Find-Rejected 'Rebasing Merge Commits') -ne [IntPtr]::Zero -or (Find-Rejected 'Rebasing Published Commit') -ne [IntPtr]::Zero) { throw 'An ordinary merge opened a rebase warning.' }
    if ((Test-RejectedGit $taskRepo @('rev-list','--parents','-1','HEAD')).Split(' ').Count -ne 2) { throw 'The ordinary merge did not rebase automatically.' }
    Capture-Rejected '08-ordinary-merge-rebased.png' $taskMain
    Record-RebaseMemory 'ordinary-rebased'
    [ordered]@{ result='passed'; fixture=$taskFixture; published_default_cancels=$true; cancel_preserves_index_and_files=$true; silent_update_still_warns=$true; approved_rebase_preserves_staged_and_working_content=$true; protected_remote_unchanged=$true; merge_warning_cancels=$true; merge_instead_preserves_history=$true; temporary_choice_preserves_preferences=$true; ordinary_merge_needs_no_warning=$true; memory=$taskMemory } | ConvertTo-Json -Depth 5 | Tee-Object -FilePath $taskResult
} catch {
    [ordered]@{ result='failed'; fixture=$taskFixture; error=$_.Exception.Message; stack=$_.ScriptStackTrace } | ConvertTo-Json | Set-Content -LiteralPath $taskResult
    throw
} finally { Stop-Rejected }
