param([switch] $CaptureOnly, [switch] $FocusOnly)
$ErrorActionPreference = 'Stop'
$taskRoot = Split-Path -Parent $PSScriptRoot
$taskFixture = Join-Path $taskRoot ('.references\navigation-menu-' + [guid]::NewGuid().ToString('N'))
$taskArtifacts = Join-Path $taskRoot 'artifacts\navigation-menu-smoke'
[System.IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
[ordered]@{result='running';fixture=$taskFixture} | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $taskArtifacts 'result.json')
$taskMenu = (& python (Join-Path $PSScriptRoot 'create-menu-fixture.py') $taskFixture) | ConvertFrom-Json
if ($LASTEXITCODE -ne 0) { throw 'Cannot create the isolated menu fixture.' }
$taskRepo = $taskMenu.repo
$taskData = $taskMenu.data
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')
function Open-MenuBranch {
    [PushSmokeInput]::Click($taskMain,355,20)
    Start-Sleep -Milliseconds 150
}
function Select-MenuBranch([string] $Name) {
    Open-MenuBranch
    [PushSmokeInput]::Type($taskMain,$Name)
    [PushSmokeInput]::Key($taskMain,13)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Key($taskMain,13)
}
function Wait-MenuBranch([string] $Name) {
    Wait-Rejected {
        $states=[regex]::Matches((Read-RejectedLog),'STATE kind=Snapshot branch="([^"]*)"')
        $states.Count -gt 0 -and $states[-1].Groups[1].Value -eq $Name
    }
    Start-Sleep -Milliseconds 150
}
function Open-MenuForm([int] $Y) {
    Open-MenuBranch
    [PushSmokeInput]::Click($taskMain,450,$Y)
    Start-Sleep -Milliseconds 150
}
try {
    Start-Rejected 'navigation-menu'
    [PushSmokeInput]::Click($taskMain,150,20)
    Capture-Rejected '01-repositories.png' $taskMain
    [PushSmokeInput]::Key($taskMain,27)
    [PushSmokeInput]::Click($taskMain,355,20)
    Capture-Rejected '02-branches.png' $taskMain
    [PushSmokeInput]::Key($taskMain,27)
    [PushSmokeInput]::Click($taskMain,20,104)
    Wait-Rejected { (Read-RejectedLog).Contains('PROJECT directory=') }
    Capture-Rejected '03-project.png' $taskMain
    if ($CaptureOnly) { return }
    if ($FocusOnly) {
        Open-MenuForm 141
        [PushSmokeInput]::Type($taskMain,'saved/focus-ї')
        [PushSmokeInput]::Key($taskMain,9)
        Start-Sleep -Milliseconds 150
        [PushSmokeInput]::Key($taskMain,32)
        Start-Sleep -Milliseconds 150
        Capture-Rejected 'focus-option.png' $taskMain
        [PushSmokeInput]::Key($taskMain,9)
        Start-Sleep -Milliseconds 150
        [PushSmokeInput]::Key($taskMain,9)
        Start-Sleep -Milliseconds 150
        [PushSmokeInput]::Key($taskMain,13)
        Wait-Rejected { Test-Path -LiteralPath (Join-Path $taskRepo '.git\refs\heads\saved\focus-ї') }
        Get-Content $taskLog | Select-String 'NAVFORM'
        if ((Test-RejectedGit $taskRepo @('branch','--show-current')) -ne 'main') { throw 'The unchecked Checkout option switched the current branch.' }
        return
    }
    [PushSmokeInput]::Key($taskMain,40)
    [PushSmokeInput]::Key($taskMain,13)
    Wait-Rejected { (Read-RejectedLog).Contains('PROJECT directory="src"') }
    [PushSmokeInput]::Key($taskMain,40)
    [PushSmokeInput]::Key($taskMain,13)
    Wait-Rejected { (Read-RejectedLog).Contains('PROJECT file=') }
    Capture-Rejected '04-project-file.png' $taskMain
    [PushSmokeInput]::Key($taskMain,27)
    [System.IO.File]::WriteAllText((Join-Path $taskRepo 'src\added.rs'),"// External tree update`n")
    Wait-Rejected { (Read-RejectedLog).Contains('directory="src" offset=0 entries=2') }
    [PushSmokeInput]::Click($taskMain,20,104)
    [PushSmokeInput]::Click($taskMain,20,104)
    [PushSmokeInput]::Key($taskMain,13)
    Wait-Rejected { (Read-RejectedLog) -match 'PROJECT file=.*added.rs' }
    Capture-Rejected '05-external-file.png' $taskMain
    [PushSmokeInput]::Key($taskMain,27)
    Select-MenuBranch 'feature/ї'
    Wait-MenuBranch 'feature/ї'
    Capture-Rejected '06-checkout.png' $taskMain
    $taskDirty=[System.IO.File]::ReadAllText((Join-Path $taskRepo 'src\main.rs'))
    Select-MenuBranch 'blocked'
    Wait-Rejected { (Read-RejectedLog).Contains('would be overwritten by checkout') }
    if ((Test-RejectedGit $taskRepo @('branch','--show-current')) -ne 'feature/ї') { throw 'The failed checkout changed the current branch.' }
    if ([System.IO.File]::ReadAllText((Join-Path $taskRepo 'src\main.rs')) -ne $taskDirty) { throw 'The checkout changed local content.' }
    Capture-Rejected '07-checkout-error.png' $taskMain
    Select-MenuBranch 'main'
    Wait-MenuBranch 'main'
    Open-MenuForm 141
    [PushSmokeInput]::Type($taskMain,'feature/ui-ї')
    [PushSmokeInput]::Key($taskMain,13)
    Wait-MenuBranch 'feature/ui-ї'
    Open-MenuForm 141
    [PushSmokeInput]::Type($taskMain,'main')
    [PushSmokeInput]::Key($taskMain,13)
    Wait-Rejected { (Read-RejectedLog).Contains('already exists') }
    Capture-Rejected '08-branch-form-error.png' $taskMain
    [PushSmokeInput]::Key($taskMain,65,$false,$true)
    [PushSmokeInput]::Type($taskMain,'feature/retry-ї')
    [PushSmokeInput]::Key($taskMain,13)
    Wait-MenuBranch 'feature/retry-ї'
    Open-MenuForm 141
    [PushSmokeInput]::Type($taskMain,'saved/ui-ї')
    [PushSmokeInput]::Key($taskMain,9)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Key($taskMain,32)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Key($taskMain,9)
    Start-Sleep -Milliseconds 150
    Capture-Rejected '08b-checkout-option.png' $taskMain
    [PushSmokeInput]::Key($taskMain,13)
    Wait-Rejected { Test-Path -LiteralPath (Join-Path $taskRepo '.git\refs\heads\saved\ui-ї') }
    if ((Test-RejectedGit $taskRepo @('branch','--show-current')) -ne 'feature/retry-ї') { throw 'The unchecked Checkout option switched the current branch.' }
    Start-Sleep -Milliseconds 300
    Open-MenuForm 166
    [PushSmokeInput]::Type($taskMain,'worktree/ui-ї')
    [PushSmokeInput]::Key($taskMain,9)
    Start-Sleep -Milliseconds 150
    $taskWorktree=Join-Path $taskFixture 'linked-worktree'
    [PushSmokeInput]::Type($taskMain,$taskWorktree)
    [PushSmokeInput]::Key($taskMain,13)
    Wait-Rejected { Test-Path -LiteralPath (Join-Path $taskWorktree '.git') }
    Wait-Rejected { (Read-RejectedLog).Contains('Created worktree') }
    if ((Test-RejectedGit $taskWorktree @('branch','--show-current')) -ne 'worktree/ui-ї') { throw 'The new worktree has the wrong branch.' }
    Capture-Rejected '09-worktree-created.png' $taskMain
    Open-MenuForm 190
    [PushSmokeInput]::Type($taskMain,'v1.0')
    [PushSmokeInput]::Key($taskMain,13)
    Wait-MenuBranch 'HEAD'
    if ((Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne (Test-RejectedGit $taskRepo @('rev-parse','v1.0'))) { throw 'The revision checkout selected the wrong commit.' }
    Capture-Rejected '10-checkout-revision.png' $taskMain
    Select-MenuBranch 'main'
    Wait-MenuBranch 'main'
    [PushSmokeInput]::Click($taskMain,150,20)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::DirectKeys($taskMain,[int[]]@(36,40,40,40,13))
    Wait-Rejected { (Read-RejectedLog) -match 'NAVIGATION branches=1 recent=\["[^"]*/visual-fixture"' }
    Capture-Rejected '11-recent-project.png' $taskMain
    [PushSmokeInput]::Click($taskMain,150,20)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::DirectKeys($taskMain,[int[]]@(36,40,13))
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Type($taskMain,$taskMenu.remote)
    [PushSmokeInput]::Key($taskMain,9)
    Start-Sleep -Milliseconds 150
    $taskClone=Join-Path $taskFixture 'cloned-fixture'
    [PushSmokeInput]::Type($taskMain,$taskClone)
    [PushSmokeInput]::Key($taskMain,13)
    Wait-Rejected { (Read-RejectedLog) -match 'NAVIGATION branches=2 recent=\["[^"]*/cloned-fixture"' }
    Capture-Rejected '12-clone-opened.png' $taskMain
    if ((Test-RejectedGit $taskClone @('rev-parse','HEAD')) -ne (Test-RejectedGit $taskMenu.remote @('rev-parse','main'))) { throw 'The clone does not contain the expected commit.' }
    Stop-Rejected
    Start-Rejected 'navigation-menu-restart'
    [PushSmokeInput]::Click($taskMain,150,20)
    Capture-Rejected '13-recent-after-restart.png' $taskMain
    [PushSmokeInput]::DirectKeys($taskMain,[int[]]@(36,40,40,40,13))
    Wait-Rejected { (Read-RejectedLog) -match 'NAVIGATION branches=2 recent=\["[^"]*/cloned-fixture"' }
    $taskProcess.Refresh()
    [ordered]@{
        result='passed'; fixture=$taskFixture; checkout_preserves_dirty_files=$true;
        failed_checkout_preserves_branch=$true; branch_error_can_retry=$true;
        keyboard_checkout_option=$true; worktree_created=$true; revision_checkout=$true;
        recent_project_opened=$true; clone_opened=$true; external_tree_update=$true;
        recent_projects_survive_restart=$true;
        working_set_mib=[math]::Round($taskProcess.WorkingSet64/1MB,2);
        private_memory_mib=[math]::Round($taskProcess.PrivateMemorySize64/1MB,2)
    } | ConvertTo-Json | Set-Content (Join-Path $taskArtifacts 'result.json')
    Get-Content (Join-Path $taskArtifacts 'result.json')
} catch {
    if($taskProcess -and -not $taskProcess.HasExited){Capture-Rejected 'failure.png' $taskMain}
    [ordered]@{result='failed';fixture=$taskFixture;error=$_.Exception.Message} | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $taskArtifacts 'result.json')
    throw
} finally { Stop-Rejected }
