$ErrorActionPreference = 'Stop'
$taskRoot = Split-Path -Parent $PSScriptRoot
$taskFixture = Join-Path $taskRoot ('.references\saved-changes-smoke-' + [guid]::NewGuid().ToString('N'))
$taskArtifacts = Join-Path $taskRoot 'artifacts\saved-changes-smoke'
[System.IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
$taskResult = Join-Path $taskArtifacts 'result.json'
[ordered]@{ result='running'; fixture=$taskFixture } | ConvertTo-Json | Set-Content -LiteralPath $taskResult
$taskRepo = & python (Join-Path $PSScriptRoot 'create-rejection-fixture.py') $taskFixture
if ($LASTEXITCODE -ne 0) { throw 'Cannot create the isolated saved changes fixture.' }
$taskWriter = Join-Path $taskFixture 'writer'
$taskRemote = Join-Path $taskFixture 'remote.git'
$taskData = Join-Path $taskFixture 'data'
$taskState = Join-Path $taskRepo '.git\rustgit-saved-updates.json'
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')
function Open-SavedChanges {
    [PushSmokeInput]::Click($taskMain,1340,903)
    Wait-Rejected { (Read-RejectedLog).Contains("STASH selected=$taskSaved") }
}
function Open-Unstash {
    [PushSmokeInput]::Click($taskMain,255,106)
    Wait-Rejected { (Find-Rejected 'Unstash Changes in rejection-fixture') -ne [IntPtr]::Zero }
    $script:taskUnstash = Find-Rejected 'Unstash Changes in rejection-fixture'
    if ([PushSmokeInput]::IsWindowEnabled($taskMain)) { throw 'Unstash did not disable its owner.' }
    Capture-Rejected 'unstash-open.png' $taskUnstash
}
function Choose-StashOptions {
    foreach($taskKey in @(9,32,9,32)) {
        [PushSmokeInput]::Keys($taskUnstash,[int[]]@($taskKey))
        Start-Sleep -Milliseconds 120
    }
    Capture-Rejected 'unstash-options.png' $taskUnstash
}
try {
    [System.IO.File]::WriteAllText((Join-Path $taskRepo 'dirty.txt'),"base`n")
    $null=Test-RejectedGit $taskRepo @('add','dirty.txt')
    $null=Test-RejectedGit $taskRepo @('commit','-m','Track dirty file')
    [System.IO.File]::WriteAllText((Join-Path $taskRepo 'older.txt'),"older user stash`n")
    $null=Test-RejectedGit $taskRepo @('add','older.txt')
    $null=Test-RejectedGit $taskRepo @('stash','push','-m','User stash')
    $taskUserStash=Test-RejectedGit $taskRepo @('rev-parse','refs/stash')
    [System.IO.File]::WriteAllText((Join-Path $taskRepo 'README.md'),"local conflict`n")
    $null=Test-RejectedGit $taskRepo @('commit','-am','Local conflict')
    [System.IO.File]::WriteAllText((Join-Path $taskWriter 'README.md'),"remote conflict`n")
    $null=Test-RejectedGit $taskWriter @('commit','-am','Remote conflict')
    $null=Test-RejectedGit $taskWriter @('push')
    $taskRemoteHead=Test-RejectedGit $taskRemote @('rev-parse','refs/heads/main')
    [System.IO.File]::WriteAllText((Join-Path $taskRepo 'dirty.txt'),"staged`n")
    $null=Test-RejectedGit $taskRepo @('add','dirty.txt')
    [System.IO.File]::WriteAllText((Join-Path $taskRepo 'dirty.txt'),"working`n")
    Start-Rejected 'before-restart'
    Push-Rejected
    Await-Rejection
    [PushSmokeInput]::Key($taskDialog,9,$true)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Key($taskDialog,32)
    Wait-Rejected { (Test-Path -LiteralPath $taskState) -and (Read-RejectedLog).Contains('Local changes remain saved in stash') }
    $taskSaved=(Get-Content -LiteralPath $taskState -Raw | ConvertFrom-Json)[0].id
    Wait-Rejected { (Read-RejectedLog).Contains('STATE kind=Snapshot') -and (Read-RejectedLog).Contains('README.md') }
    Capture-Rejected '01-conflict-saved.png' $taskMain
    Stop-Rejected

    Start-Rejected 'after-restart'
    Capture-Rejected '02-recovery-after-restart.png' $taskMain
    Open-SavedChanges
    Capture-Rejected '03-stashes.png' $taskMain
    [PushSmokeInput]::Click($taskMain,175,166)
    Wait-Rejected { (Read-RejectedLog) -match 'PREVIEW patch="[^\r\n]*\+working' }
    Capture-Rejected '04-saved-diff.png' $taskMain
    $taskIndex=[Convert]::ToBase64String([System.IO.File]::ReadAllBytes((Join-Path $taskRepo '.git\index')))
    Open-Unstash
    Choose-StashOptions
    [PushSmokeInput]::Click($taskUnstash,400,256)
    Wait-Rejected { (Read-RejectedLog).Contains('Finish the current Git operation and resolve conflicts') }
    if ([Convert]::ToBase64String([System.IO.File]::ReadAllBytes((Join-Path $taskRepo '.git\index'))) -ne $taskIndex) { throw 'The blocked restoration changed the index.' }
    Capture-Rejected '05-restore-blocked-during-merge.png' $taskMain

    [System.IO.File]::WriteAllText((Join-Path $taskRepo 'README.md'),"resolved`n")
    $null=Test-RejectedGit $taskRepo @('add','README.md')
    $null=Test-RejectedGit $taskRepo @('commit','-m','Resolve merge')
    Start-Sleep -Milliseconds 800
    $taskIndex=[Convert]::ToBase64String([System.IO.File]::ReadAllBytes((Join-Path $taskRepo '.git\index')))
    Open-Unstash
    Choose-StashOptions
    [PushSmokeInput]::Key($taskUnstash,27)
    Wait-Rejected { (Find-Rejected 'Unstash Changes in rejection-fixture') -eq [IntPtr]::Zero }
    if ([Convert]::ToBase64String([System.IO.File]::ReadAllBytes((Join-Path $taskRepo '.git\index'))) -ne $taskIndex) { throw 'Cancel changed the index.' }
    if ((Get-Content -LiteralPath $taskState -Raw | ConvertFrom-Json)[0].phase -ne 'Ready') { throw 'Cancel changed the saved update state.' }
    Open-Unstash
    Choose-StashOptions
    [PushSmokeInput]::Click($taskUnstash,400,256)
    Wait-Rejected { (Test-RejectedGit $taskRepo @('show',':dirty.txt')) -eq 'staged' }
    Wait-Rejected { (Read-RejectedLog).Contains('Local changes restored.') }
    Wait-Rejected { (Read-RejectedLog) -match 'STATE kind=Stashes[^\r\n]*changes=\["dirty.txt"\][^\r\n]*diff_open=false' }
    if ([System.IO.File]::ReadAllText((Join-Path $taskRepo 'dirty.txt')) -ne "working`n") { throw 'Restoration lost the working content.' }
    if ((Test-RejectedGit $taskRepo @('rev-parse','refs/stash')) -ne $taskUserStash) { throw 'Restoration removed another stash.' }
    if ((Test-RejectedGit $taskRemote @('rev-parse','refs/heads/main')) -ne $taskRemoteHead) { throw 'Restoration pushed a commit.' }
    $taskPendingStates=@(Get-Content -LiteralPath $taskState -Raw | ConvertFrom-Json) | Where-Object { $_.id -eq $taskSaved -and $_.phase -ne 'Restored' }
    if ($taskPendingStates) { throw 'Restoration kept an unfinished recovery record.' }
    Capture-Rejected '06-restored.png' $taskMain
    Stop-Rejected
    Start-Rejected 'completed-restart'
    Capture-Rejected '07-completed-after-restart.png' $taskMain
    if ((Test-RejectedGit $taskRepo @('show',':dirty.txt')) -ne 'staged') { throw 'Restart changed staged content.' }
    $taskProcess.Refresh()
    [ordered]@{ result='passed'; fixture=$taskFixture; recovery_survives_restart=$true; saved_diff_works=$true; active_merge_blocks_restore=$true; cancel_preserves_index=$true; staged_and_working_content_restored=$true; user_stash_preserved=$true; restoration_does_not_push=$true; completion_survives_restart=$true; working_set_mib=[math]::Round($taskProcess.WorkingSet64/1MB,2); private_memory_mib=[math]::Round($taskProcess.PrivateMemorySize64/1MB,2) } | ConvertTo-Json | Tee-Object -FilePath $taskResult
} catch {
    [ordered]@{ result='failed'; fixture=$taskFixture; error=$_.Exception.Message; stack=$_.ScriptStackTrace } | ConvertTo-Json | Set-Content -LiteralPath $taskResult
    throw
} finally { Stop-Rejected }
