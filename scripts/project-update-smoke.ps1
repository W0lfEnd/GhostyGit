$ErrorActionPreference = 'Stop'
if ($env:RUSTGIT_ISOLATED_DESKTOP -ne '1') {
    & (Join-Path $PSScriptRoot 'native-desktop.ps1') -TestScript $PSCommandPath -OutputPath 'artifacts/project-update-native.log'
    exit $LASTEXITCODE
}

$taskRoot = Split-Path -Parent $PSScriptRoot
$taskFixture = Join-Path $taskRoot ('.references/project-update-' + [guid]::NewGuid().ToString('N'))
$taskArtifacts = Join-Path $taskRoot 'artifacts/project-update-smoke'
[IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
$taskMenu = (& python (Join-Path $PSScriptRoot 'create-menu-fixture.py') $taskFixture) | ConvertFrom-Json
if ($LASTEXITCODE -ne 0) { throw 'Cannot create the project update fixture.' }
$taskRepo = $taskMenu.repo
$taskData = $taskMenu.data
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')

$taskWriter = Join-Path $taskFixture 'writer'
$null = Test-RejectedGit $taskFixture @('clone', $taskMenu.remote, $taskWriter)
$null = Test-RejectedGit $taskWriter @('config', 'user.name', 'Update Project Fixture')
$null = Test-RejectedGit $taskWriter @('config', 'user.email', 'update@example.invalid')
$null = Test-RejectedGit $taskWriter @('config', 'commit.gpgsign', 'false')
function Publish-Update([string] $File) {
    [IO.File]::WriteAllText((Join-Path $taskWriter $File), "Upstream update")
    $null = Test-RejectedGit $taskWriter @('add', '--', $File)
    $null = Test-RejectedGit $taskWriter @('commit', '-m', $File)
    $null = Test-RejectedGit $taskWriter @('push', 'origin', 'main')
    return Test-RejectedGit $taskWriter @('rev-parse', 'HEAD')
}
function Open-Update([bool] $Force = $false) {
    if ($Force) {
        [PushSmokeInput]::ClickModified($taskMain,272,20,$true,$false)
    } else {
        [PushSmokeInput]::Key($taskMain,84,$false,$true)
    }
    Wait-Rejected { (Find-Rejected 'Update Project') -ne [IntPtr]::Zero }
    $dialog = Find-Rejected 'Update Project'
    if ([PushSmokeInput]::IsWindowEnabled($taskMain) -or [PushSmokeInput]::GetWindow($dialog,4) -ne $taskMain) {
        throw 'Update Project must be modal to the current window.'
    }
    return $dialog
}
function Open-Reset([IntPtr] $Dialog) {
    [PushSmokeInput]::Click($Dialog,308,140)
    Wait-Rejected { (Find-Rejected 'Reset to the Remote Branch') -eq $Dialog }
}

$taskUpstream = Publish-Update 'incoming.txt'
[IO.File]::WriteAllText((Join-Path $taskRepo 'local.txt'), 'Local commit')
$null = Test-RejectedGit $taskRepo @('add', '--', 'local.txt')
$null = Test-RejectedGit $taskRepo @('commit', '-m', 'Local rebase commit')
$taskSource = Test-RejectedGit $taskRepo @('rev-parse', 'HEAD')
$taskBeforeFetch = Test-RejectedGit $taskRepo @('rev-parse', 'refs/remotes/origin/main')
$taskMainFile = Join-Path $taskRepo 'src/main.rs'
$null = Test-RejectedGit $taskRepo @('add', '--', 'src/main.rs')
$taskStaged = Test-RejectedGit $taskRepo @('show', ':src/main.rs')
[IO.File]::AppendAllText($taskMainFile, "// Unstaged edit")
$taskWork = [IO.File]::ReadAllText($taskMainFile)

try {
    Start-Rejected 'update-project'
    $taskDialog = Open-Update
    Capture-Rejected '01-update-project.png' $taskDialog
    Open-Reset $taskDialog
    Capture-Rejected '02-reset-confirmation.png' $taskDialog
    [PushSmokeInput]::DirectKeys($taskDialog,[int[]]@(27))
    Wait-Rejected { [PushSmokeInput]::IsWindowEnabled($taskMain) }
    if ((Test-RejectedGit $taskRepo @('rev-parse', 'HEAD')) -ne $taskSource -or
        (Test-RejectedGit $taskRepo @('rev-parse', 'refs/remotes/origin/main')) -ne $taskBeforeFetch) {
        throw 'Cancel changed the local or tracking branch.'
    }

    $taskDialog = Open-Update
    [PushSmokeInput]::Click($taskDialog,140,90)
    [PushSmokeInput]::Click($taskDialog,90,140)
    Capture-Rejected '03-rebase-and-skip.png' $taskDialog
    [PushSmokeInput]::DirectKeys($taskDialog,[int[]]@(13))
    Wait-Rejected { (Test-RejectedGit $taskRepo @('merge-base', 'HEAD', 'origin/main')) -eq $taskUpstream }
    Wait-Rejected { (Read-RejectedLog).Contains('STATE kind=Mutation') }
    if ((Test-RejectedGit $taskRepo @('log', '-1', '--format=%s')) -ne 'Local rebase commit' -or
        (Test-RejectedGit $taskRepo @('show', ':src/main.rs')) -cne $taskStaged -or
        [IO.File]::ReadAllText($taskMainFile) -cne $taskWork) {
        throw 'Rebase did not replay the local commit and restore the staged and unstaged edits.'
    }
    Stop-Rejected

    $taskUpstream = Publish-Update 'after-restart.txt'
    Start-Rejected 'update-restarted'
    [PushSmokeInput]::Key($taskMain,84,$false,$true)
    Wait-Rejected { (Test-RejectedGit $taskRepo @('merge-base', 'HEAD', 'origin/main')) -eq $taskUpstream }
    Wait-Rejected { (Read-RejectedLog).Contains('STATE kind=Mutation') }
    if ((Find-Rejected 'Update Project') -ne [IntPtr]::Zero -or
        (Test-RejectedGit $taskRepo @('log', '-1', '--format=%s')) -ne 'Local rebase commit') {
        throw 'The saved Rebase method or skip-dialog choice was lost.'
    }
    $taskDialog = Open-Update $true
    Open-Reset $taskDialog
    [PushSmokeInput]::DirectKeys($taskDialog,[int[]]@(13))
    Wait-Rejected { (Test-RejectedGit $taskRepo @('rev-parse', 'HEAD')) -eq $taskUpstream }
    Wait-Rejected { (Read-RejectedLog).Contains("Reset 'main' to 'origin/main'.") }
    if ((Test-RejectedGit $taskRepo @('show', ':src/main.rs')) -cne $taskStaged -or
        [IO.File]::ReadAllText($taskMainFile) -cne $taskWork -or
        (Test-RejectedGit $taskRepo @('branch', '--show-current')) -ne 'main') {
        throw 'Reset changed the active branch or unrelated local changes.'
    }
    [ordered]@{
        result = 'passed'; modal_owner = $true; cancel_keeps_refs = $true; rebase = $true
        preserves_local_edits = $true; skip_persists = $true; shift_reopens = $true; confirmed_reset = $true
    } | ConvertTo-Json | Tee-Object -FilePath (Join-Path $taskArtifacts 'result.json')
} finally {
    Stop-Rejected
}
