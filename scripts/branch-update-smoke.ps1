$ErrorActionPreference = 'Stop'
if ($env:RUSTGIT_ISOLATED_DESKTOP -ne '1') {
    & (Join-Path $PSScriptRoot 'native-desktop.ps1') -TestScript $PSCommandPath -OutputPath 'artifacts/branch-update-native.log'
    if ($LASTEXITCODE -ne 0) { throw 'The branch update test failed.' }
    return
}

$taskRoot = Split-Path -Parent $PSScriptRoot
$taskFixture = Join-Path $taskRoot ('.references/branch-update-' + [guid]::NewGuid().ToString('N'))
$taskArtifacts = Join-Path $taskRoot 'artifacts/branch-update-smoke'
[IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
$taskMenu = (& python (Join-Path $PSScriptRoot 'create-menu-fixture.py') $taskFixture) | ConvertFrom-Json
if ($LASTEXITCODE -ne 0) { throw 'Cannot create the branch update fixture.' }
$taskRepo = $taskMenu.repo
$taskData = $taskMenu.data
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')

$taskUpstream = Join-Path $taskFixture 'upstream'
$null = Test-RejectedGit $taskRepo @('push', 'origin', 'main')
$null = Test-RejectedGit $taskRepo @('switch', '-c', 'topic', '--no-track')
$null = Test-RejectedGit $taskFixture @('clone', $taskMenu.remote, $taskUpstream)
$null = Test-RejectedGit $taskUpstream @('config', 'user.name', 'Update Fixture')
$null = Test-RejectedGit $taskUpstream @('config', 'user.email', 'update@example.invalid')
$null = Test-RejectedGit $taskUpstream @('config', 'commit.gpgsign', 'false')
[IO.File]::WriteAllText((Join-Path $taskUpstream 'incoming.txt'), "Upstream`n")
[IO.File]::WriteAllText((Join-Path $taskUpstream 'deleted.txt'), "File slated for deletion`n")
[IO.File]::WriteAllText((Join-Path $taskUpstream 'old-name.txt'), "File slated for renaming`n")
$null = Test-RejectedGit $taskUpstream @('add', '--', 'incoming.txt', 'deleted.txt', 'old-name.txt')
$null = Test-RejectedGit $taskUpstream @('commit', '-m', 'Publish update')
$null = Test-RejectedGit $taskUpstream @('push', 'origin', 'main')

$taskExpected = Test-RejectedGit $taskUpstream @('rev-parse', 'HEAD')
$taskMainFile = Join-Path $taskRepo 'src/main.rs'
$null = Test-RejectedGit $taskRepo @('add', '--', 'src/main.rs')
[IO.File]::AppendAllText($taskMainFile, "// Unstaged edit`n")
[IO.File]::WriteAllText((Join-Path $taskRepo 'untracked.txt'), "Untracked`n")
$taskWork = [IO.File]::ReadAllText($taskMainFile)
$taskHead = Test-RejectedGit $taskRepo @('rev-parse', 'HEAD')
$taskIndex = Test-RejectedGit $taskRepo @('write-tree')

try {
    Start-Rejected 'branch-update'
    [PushSmokeInput]::Click($taskMain,355,20)
    Start-Sleep -Milliseconds 200
    [PushSmokeInput]::Type($taskMain,'main')
    Start-Sleep -Milliseconds 200
    [PushSmokeInput]::DirectKeys($taskMain,[int[]]@(36,13))
    Wait-Rejected { (Read-RejectedLog) -match 'BRANCH_ACTIONS_READY index=\d+ focused=true' }
    [PushSmokeInput]::DirectKeys($taskMain,[int[]]@(36,40,40,40,40))
    Capture-Rejected '01-update-menu.png' $taskMain
    [PushSmokeInput]::DirectKeys($taskMain,[int[]]@(13))
    Wait-Rejected { (Read-RejectedLog).Contains("Updated branch 'main'.") }

    if ((Test-RejectedGit $taskRepo @('rev-parse', 'refs/heads/main')) -ne $taskExpected -or
        (Test-RejectedGit $taskRepo @('rev-parse', 'refs/remotes/origin/main')) -ne $taskExpected) {
        throw 'Update did not fetch and fast-forward main.'
    }
    if ((Test-RejectedGit $taskRepo @('branch', '--show-current')) -ne 'topic' -or
        (Test-RejectedGit $taskRepo @('rev-parse', 'HEAD')) -ne $taskHead -or
        (Test-RejectedGit $taskRepo @('write-tree')) -ne $taskIndex -or
        [IO.File]::ReadAllText($taskMainFile) -cne $taskWork -or
        [IO.File]::ReadAllText((Join-Path $taskRepo 'untracked.txt')) -cne "Untracked`n" -or
        (Test-Path -LiteralPath (Join-Path $taskRepo 'incoming.txt'))) {
        throw 'Update changed the active worktree or index.'
    }
    Capture-Rejected '02-updated-main.png' $taskMain
    Stop-Rejected

    $null = Test-RejectedGit $taskRepo @('restore', '--staged', '--worktree', '--', 'src/main.rs')
    $null = Test-RejectedGit $taskRepo @('switch', 'main')
    $null = Test-RejectedGit $taskRepo @('config', 'pull.rebase', 'false')
    $null = Test-RejectedGit $taskRepo @('config', 'diff.renames', 'true')
    [IO.File]::WriteAllText((Join-Path $taskUpstream 'extra-incoming.txt'), "Second upstream update`n")
    $null = Test-RejectedGit $taskUpstream @('add', '--', 'extra-incoming.txt')
    $null = Test-RejectedGit $taskUpstream @('commit', '-m', 'Publish another update')
    $null = Test-RejectedGit $taskUpstream @('push', 'origin', 'main')
    $taskLatestUpstream = Test-RejectedGit $taskUpstream @('rev-parse', 'HEAD')
    $null = Test-RejectedGit $taskRepo @('fetch', 'origin')

    Start-Rejected 'branch-behind'
    Capture-Rejected '03-behind-only.png' $taskMain
    Stop-Rejected

    [IO.File]::WriteAllText((Join-Path $taskRepo 'added.txt'), "New local file`n")
    [IO.File]::AppendAllText((Join-Path $taskRepo 'incoming.txt'), "Local edit`n")
    $null = Test-RejectedGit $taskRepo @('rm', '--', 'deleted.txt')
    $null = Test-RejectedGit $taskRepo @('mv', 'old-name.txt', 'renamed.txt')
    $null = Test-RejectedGit $taskRepo @('add', '--', 'added.txt', 'incoming.txt')
    $null = Test-RejectedGit $taskRepo @('commit', '-m', 'Mixed local changes')
    $taskLocalCommit = Test-RejectedGit $taskRepo @('rev-parse', 'HEAD')
    if ((Test-RejectedGit $taskRepo @('rev-list', '--left-right', '--count', 'HEAD...origin/main')) -notmatch '^1\s+1$') {
        throw 'The fixture must have one incoming and one outgoing commit.'
    }

    Start-Rejected 'branch-diverged'
    Capture-Rejected '04-diverged.png' $taskMain
    [PushSmokeInput]::Click($taskMain,610,134)
    Wait-Rejected { (Read-RejectedLog) -match "STATE kind=Selection .*selected_id=$taskLocalCommit" }
    Capture-Rejected '05-commit-file-statuses.png' $taskMain

    [PushSmokeInput]::Click($taskMain,355,20)
    Start-Sleep -Milliseconds 200
    [PushSmokeInput]::Type($taskMain,'main')
    Start-Sleep -Milliseconds 200
    [PushSmokeInput]::DirectKeys($taskMain,[int[]]@(36,13))
    Wait-Rejected { (Read-RejectedLog) -match 'BRANCH_ACTIONS_READY index=\d+ focused=true' }
    [PushSmokeInput]::DirectKeys($taskMain,[int[]]@(36,40,40,40))
    Wait-Rejected { (Read-RejectedLog) -match 'MENU_CURSOR settings=false cursor=7' }
    Capture-Rejected '06-current-update-menu.png' $taskMain
    [PushSmokeInput]::DirectKeys($taskMain,[int[]]@(13))
    Wait-Rejected { (Read-RejectedLog).Contains("Updated branch 'main'.") }
    if ((Test-RejectedGit $taskRepo @('branch', '--show-current')) -ne 'main' -or
        (Test-RejectedGit $taskRepo @('rev-parse', 'HEAD^1')) -ne $taskLocalCommit -or
        (Test-RejectedGit $taskRepo @('rev-parse', 'HEAD^2')) -ne $taskLatestUpstream -or
        -not (Test-Path -LiteralPath (Join-Path $taskRepo 'extra-incoming.txt'))) {
        throw 'Update did not integrate the tracked branch into the checked out branch.'
    }
    Capture-Rejected '07-current-branch-updated.png' $taskMain
    [ordered]@{result='passed'; fixture=$taskFixture; target_updated=$true; head_unchanged=$true; index_unchanged=$true; local_files_unchanged=$true; current_branch_update=$true; divergence_integrated=$true} |
        ConvertTo-Json | Tee-Object -FilePath (Join-Path $taskArtifacts 'result.json')
} finally {
    Stop-Rejected
}
