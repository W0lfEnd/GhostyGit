$ErrorActionPreference = 'Stop'
$taskRoot = Split-Path -Parent $PSScriptRoot
$taskFixture = Join-Path $taskRoot ('.references\rejected-push-smoke-' + [guid]::NewGuid().ToString('N'))
$taskArtifacts = Join-Path $taskRoot 'artifacts\rejected-push-smoke'
[System.IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
$taskResult = Join-Path $taskArtifacts 'result.json'
[ordered]@{ result='running'; fixture=$taskFixture } | ConvertTo-Json | Set-Content -LiteralPath $taskResult
$taskRepo = & python (Join-Path $PSScriptRoot 'create-rejection-fixture.py') $taskFixture
if ($LASTEXITCODE -ne 0) { throw 'Cannot create the isolated rejected push fixture.' }
$taskWriter = Join-Path $taskFixture 'writer'
$taskRemote = Join-Path $taskFixture 'remote.git'
$taskData = Join-Path $taskFixture 'data'
. (Join-Path $PSScriptRoot 'native-input.ps1')

. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')

try {
    Start-Rejected 'first-run'
    $taskHead=Test-RejectedGit $taskRepo @('rev-parse','HEAD')
    $taskRemoteHead=Test-RejectedGit $taskRemote @('rev-parse','refs/heads/main')
    $taskIndex=[Convert]::ToBase64String([System.IO.File]::ReadAllBytes((Join-Path $taskRepo '.git\index')))
    Push-Rejected
    Await-Rejection
    Capture-Rejected '01-push-rejected.png' $taskDialog
    [PushSmokeInput]::Click($taskDialog,28,184)
    Capture-Rejected '01-cancel-choice.png' $taskDialog
    [PushSmokeInput]::Key($taskDialog,27)
    Wait-Rejected { (Find-Rejected 'Push Rejected') -eq [IntPtr]::Zero -and [PushSmokeInput]::IsWindowEnabled($taskMain) }
    if ((Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $taskHead -or (Test-RejectedGit $taskRemote @('rev-parse','refs/heads/main')) -ne $taskRemoteHead) { throw 'Cancel changed a branch.' }
    if ([Convert]::ToBase64String([System.IO.File]::ReadAllBytes((Join-Path $taskRepo '.git\index'))) -ne $taskIndex) { throw 'Cancel changed the index.' }
    if (Get-ChildItem -LiteralPath (Join-Path $taskData 'projects') -Filter '*.json' -ErrorAction SilentlyContinue) { throw 'Cancel saved the update choice.' }

    Push-Rejected
    Await-Rejection
    Capture-Rejected '02-choose-merge.png' $taskDialog
    [PushSmokeInput]::Key($taskDialog,9,$true)
    [PushSmokeInput]::Key($taskDialog,32)
    Wait-Pushed
    if ((Test-RejectedGit $taskRepo @('rev-list','--parents','-1','HEAD')).Split(' ').Count -ne 3) { throw 'Merge did not retain both histories.' }
    Capture-Rejected '03-merge-pushed.png' $taskMain

    Advance-Rejected 'second'
    Push-Rejected
    Await-Rejection
    Capture-Rejected '04-choose-rebase.png' $taskDialog
    [PushSmokeInput]::Click($taskDialog,28,184)
    Capture-Rejected '04-remember-rebase.png' $taskDialog
    [PushSmokeInput]::Click($taskDialog,507,246)
    Wait-Pushed
    if ((Test-RejectedGit $taskRepo @('rev-list','--parents','-1','HEAD')).Split(' ').Count -ne 2) { throw 'Rebase did not create a linear update.' }
    if ((Test-RejectedGit $taskRemote @('show','main:second-local.txt')) -ne 'local second') { throw 'The rebase lost the local commit.' }
    $taskPreference=Get-ChildItem -LiteralPath (Join-Path $taskData 'projects') -Filter '*.json' | Select-Object -First 1
    $taskSaved=Get-Content -LiteralPath $taskPreference.FullName -Raw | ConvertFrom-Json
    if (-not $taskSaved.push.auto_update -or $taskSaved.push.update_method -ne 'Rebase') { throw 'The update method was not saved.' }
    Stop-Rejected

    Advance-Rejected 'third'
    Start-Rejected 'second-run'
    Push-Rejected
    Wait-Pushed
    if ((Find-Rejected 'Push Rejected') -ne [IntPtr]::Zero) { throw 'The saved update method still opened the dialog.' }
    Capture-Rejected '05-silent-rebase.png' $taskMain
    [PushSmokeInput]::Click($taskMain,1442,22)
    Wait-Rejected { (Read-RejectedLog).Contains('STATE kind=Preferences') }
    Capture-Rejected '06-git-settings.png' $taskMain
    [PushSmokeInput]::Click($taskMain,530,491)
    [PushSmokeInput]::Click($taskMain,666,455)
    Capture-Rejected '06-settings-edited.png' $taskMain
    [PushSmokeInput]::Click($taskMain,966,550)
    Wait-Rejected { $saved=Get-Content -LiteralPath $taskPreference.FullName -Raw | ConvertFrom-Json; -not $saved.push.auto_update }
    Capture-Rejected '07-auto-update-disabled.png' $taskMain
    Advance-Rejected 'fourth'
    Push-Rejected
    Await-Rejection
    Capture-Rejected '08-rejection-after-settings.png' $taskDialog
    [PushSmokeInput]::Key($taskDialog,27)
    [ordered]@{ result='passed'; fixture=$taskFixture; cancel_preserves_refs_and_index=$true; cancel_does_not_save=$true; merge_and_retry=$true; rebase_and_retry=$true; saved_method_survives_restart=$true; silent_retry=$true; settings_disable_automatic_update=$true } | ConvertTo-Json | Tee-Object -FilePath $taskResult
} catch {
    [ordered]@{ result='failed'; fixture=$taskFixture; error=$_.Exception.Message; stack=$_.ScriptStackTrace } | ConvertTo-Json | Set-Content -LiteralPath $taskResult
    throw
} finally { Stop-Rejected }
