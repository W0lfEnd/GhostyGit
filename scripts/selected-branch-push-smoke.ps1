$ErrorActionPreference = 'Stop'
$taskRoot = Split-Path -Parent $PSScriptRoot
$taskFixture = Join-Path $taskRoot ('.references\selected-push-' + [guid]::NewGuid().ToString('N'))
$taskArtifacts = Join-Path $taskRoot 'artifacts\selected-branch-push-smoke'
[System.IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
$taskMenu = (& python (Join-Path $PSScriptRoot 'create-menu-fixture.py') $taskFixture) | ConvertFrom-Json
if ($LASTEXITCODE -ne 0) { throw 'Cannot create the selected branch fixture.' }
$taskRepo = $taskMenu.repo
$taskData = $taskMenu.data
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')
$null = Test-RejectedGit $taskRepo @('switch','feature/ї')
[System.IO.File]::WriteAllText((Join-Path $taskRepo 'feature.txt'),"Selected branch only`n")
$null = Test-RejectedGit $taskRepo @('add','--','feature.txt')
$null = Test-RejectedGit $taskRepo @('commit','-m','Selected branch commit')
$taskSource = Test-RejectedGit $taskRepo @('rev-parse','HEAD')
$null = Test-RejectedGit $taskRepo @('switch','main')
$taskHead = Test-RejectedGit $taskRepo @('rev-parse','HEAD')
$taskIndex = Test-RejectedGit $taskRepo @('write-tree')
$taskDirty = [System.IO.File]::ReadAllText((Join-Path $taskRepo 'src\main.rs'))
$taskRemoteMain = Test-RejectedGit $taskMenu.remote @('rev-parse','main')
try {
    Start-Rejected 'selected-push'
    [PushSmokeInput]::Click($taskMain,355,20)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Type($taskMain,'feature/ї')
    [PushSmokeInput]::Key($taskMain,13)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::DirectKeys($taskMain,[int[]]@(36,40,40,40,40,13))
    Wait-Rejected { (Find-Rejected 'Push Commits to push-fixture') -ne [IntPtr]::Zero -and (Read-RejectedLog).Contains('files=["feature.txt"]') }
    $taskPush = Find-Rejected 'Push Commits to push-fixture'
    if ((Read-RejectedLog) -notmatch 'source=Some\("feature/ї"\)') { throw 'Push did not select the menu branch.' }
    Capture-Rejected '01-selected-source.png' $taskPush
    $taskPlans = [regex]::Matches((Read-RejectedLog),'PUSH kind=PushPlan').Count
    [PushSmokeInput]::Key($taskPush,113)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Key($taskPush,65,$false,$true)
    [PushSmokeInput]::Type($taskPush,'review/ї')
    [PushSmokeInput]::Key($taskPush,13)
    Wait-Rejected { [regex]::Matches((Read-RejectedLog),'PUSH kind=PushPlan').Count -gt $taskPlans -and (Read-RejectedLog) -match 'target=Some\(Target \{ remote: "origin", branch: "review/ї" \}\) source=Some\("feature/ї"\)' }
    Capture-Rejected '02-retargeted-selected-source.png' $taskPush
    [PushSmokeInput]::Click($taskPush,635,517)
    Wait-Rejected { Test-Path -LiteralPath (Join-Path $taskMenu.remote 'refs\heads\review\ї') }
    Wait-Rejected { (Find-Rejected 'Push Commits to push-fixture') -eq [IntPtr]::Zero }
    if ((Test-RejectedGit $taskMenu.remote @('rev-parse','refs/heads/review/ї')) -ne $taskSource) { throw 'The push published the wrong source commit.' }
    if ((Test-RejectedGit $taskMenu.remote @('rev-parse','main')) -ne $taskRemoteMain) { throw 'The selected push changed remote main.' }
    if ((Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $taskHead -or (Test-RejectedGit $taskRepo @('branch','--show-current')) -ne 'main') { throw 'The selected push changed HEAD.' }
    if ((Test-RejectedGit $taskRepo @('write-tree')) -ne $taskIndex -or [System.IO.File]::ReadAllText((Join-Path $taskRepo 'src\main.rs')) -ne $taskDirty) { throw 'The selected push changed local content.' }
    Start-Sleep -Milliseconds 350
    $taskPlans = [regex]::Matches((Read-RejectedLog),'PUSH kind=PushPlan').Count
    [PushSmokeInput]::Key($taskMain,75,$true,$true)
    Wait-Rejected { [regex]::Matches((Read-RejectedLog),'PUSH kind=PushPlan').Count -gt $taskPlans -and (Find-Rejected 'Push Commits to push-fixture') -ne [IntPtr]::Zero }
    $taskLastPlan = ([regex]::Matches((Read-RejectedLog),'PUSH kind=PushPlan[^\r\n]*'))[-1].Value
    if ($taskLastPlan -notmatch 'source=Some\("main"\)') { throw 'Ordinary Push retained the previous menu source.' }
    Capture-Rejected '03-ordinary-push-source.png' (Find-Rejected 'Push Commits to push-fixture')
    [ordered]@{result='passed'; fixture=$taskFixture; selected_source_published=$true; retarget_keeps_source=$true; head_unchanged=$true; index_unchanged=$true; dirty_files_unchanged=$true; ordinary_push_uses_head=$true} | ConvertTo-Json | Set-Content (Join-Path $taskArtifacts 'result.json')
    Get-Content (Join-Path $taskArtifacts 'result.json')
} finally { Stop-Rejected }
