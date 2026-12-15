$ErrorActionPreference = 'Stop'
$taskRoot = Split-Path -Parent $PSScriptRoot
$taskFixture = Join-Path $taskRoot ('.references\branch-state-' + [guid]::NewGuid().ToString('N'))
$taskArtifacts = Join-Path $taskRoot 'artifacts\branch-state-smoke'
[System.IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
$taskResult=Join-Path $taskArtifacts 'result.json'
if(Test-Path -LiteralPath $taskResult) { Remove-Item -LiteralPath $taskResult }
$taskMenu = (& python (Join-Path $PSScriptRoot 'create-menu-fixture.py') $taskFixture) | ConvertFrom-Json
if ($LASTEXITCODE -ne 0) { throw 'Cannot create the isolated branch fixture.' }
$taskRepo = $taskMenu.repo
$taskData = $taskMenu.data
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')
foreach($name in @('feature/nested/two10','feature/nested/two2')) { $null=Test-RejectedGit $taskRepo @('branch',$name) }
$taskHead=Test-RejectedGit $taskRepo @('rev-parse','HEAD')
$taskIndex=Test-RejectedGit $taskRepo @('write-tree')
$taskDirty=[System.IO.File]::ReadAllText((Join-Path $taskRepo 'src\main.rs'))
function Open-StateMenu {
    [PushSmokeInput]::Click($taskMain,355,20)
    Start-Sleep -Milliseconds 200
}
function State-File([string] $Suffix) {
    if(-not (Test-Path -LiteralPath (Join-Path $taskData 'projects'))) { return $null }
    return Get-ChildItem -LiteralPath (Join-Path $taskData 'projects') -Filter "*.$Suffix.json" | Select-Object -First 1
}
function Read-State([string] $Suffix) {
    $file=State-File $Suffix
    if(-not $file) { return $null }
    return (Get-Content -LiteralPath $file.FullName -Raw | ConvertFrom-Json)[1]
}
function Close-State {
    $null=[PushSmokeInput]::SendMessageW($taskMain,0x10,[IntPtr]::Zero,[IntPtr]::Zero)
    if(-not $taskProcess.WaitForExit(5000)) { throw 'The client did not close after it saved its preferences.' }
    Stop-Rejected
}
function Toggle-StateFilter {
    [PushSmokeInput]::Click($taskMain,676,66)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Click($taskMain,500,107)
}
try {
    Start-Rejected 'state-initial'
    Open-StateMenu
    [PushSmokeInput]::Click($taskMain,440,278)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Click($taskMain,440,374)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Click($taskMain,440,398)
    Wait-Rejected { $state=Read-State 'branch-tree'; $state -and $state.remote -and $state.folders -contains 'refs/heads/feature' -and $state.folders -contains 'refs/remotes/origin' }
    Capture-Rejected '01-expanded-groups.png' $taskMain
    $taskFavorites=[regex]::Matches((Read-RejectedLog),'BRANCH_FAVORITE reference="refs/heads/main"').Count
    for($count=0;$count -lt 3;$count++) { [PushSmokeInput]::Click($taskMain,390,254) }
    Wait-Rejected { [regex]::Matches((Read-RejectedLog),'BRANCH_FAVORITE reference="refs/heads/main"').Count -eq $taskFavorites+3 }
    Wait-Rejected { $state=Read-State 'favorites'; $state -and $state.overrides.'refs/heads/main' -eq $false }
    for($count=0;$count -lt 3;$count++) { [PushSmokeInput]::Click($taskMain,390,254) }
    Wait-Rejected { [regex]::Matches((Read-RejectedLog),'BRANCH_FAVORITE reference="refs/heads/main"').Count -eq $taskFavorites+6 }
    Wait-Rejected { $state=Read-State 'favorites'; $state -and $null -eq $state.overrides.'refs/heads/main' }
    Capture-Rejected '02-rapid-favorites.png' $taskMain
    Toggle-StateFilter
    Close-State
    if((Read-State 'branches').filter_actions) { throw 'Immediate closing lost the filter choice.' }

    Start-Rejected 'state-filter-restart'
    Open-StateMenu
    Wait-Rejected { (Read-RejectedLog).Contains('filter_actions=false') }
    Capture-Rejected '03-restored-groups.png' $taskMain
    $taskTree=Read-State 'branch-tree'
    if(-not $taskTree.remote -or $taskTree.folders -notcontains 'refs/heads/feature' -or $taskTree.folders -notcontains 'refs/remotes/origin' -or $taskTree.folders -contains 'refs/heads/feature/nested') { throw 'The saved tree levels do not match the reference.' }
    Toggle-StateFilter
    Wait-Rejected { (Read-State 'branches').filter_actions }
    [PushSmokeInput]::Click($taskMain,390,254)
    Close-State
    if((Read-State 'favorites').overrides.'refs/heads/main' -ne $false) { throw 'Immediate closing lost the favorite choice.' }

    Start-Rejected 'state-favorite-restart'
    Open-StateMenu
    [PushSmokeInput]::Click($taskMain,440,374)
    Close-State
    if((Read-State 'branch-tree').remote) { throw 'Immediate closing lost the collapsed group.' }

    foreach($part in @('branches','favorites','branch-tree')) {
        Start-Rejected ('state-close-error-' + $part)
        Open-StateMenu
        $taskLocked=State-File $part
        $taskBefore=[System.IO.File]::ReadAllText($taskLocked.FullName)
        $taskLocked.Attributes=$taskLocked.Attributes -bor [System.IO.FileAttributes]::ReadOnly
        switch($part) {
            'branches' { Toggle-StateFilter }
            'favorites' { [PushSmokeInput]::Click($taskMain,390,254) }
            'branch-tree' { [PushSmokeInput]::Click($taskMain,440,374) }
        }
        $null=[PushSmokeInput]::SendMessageW($taskMain,0x10,[IntPtr]::Zero,[IntPtr]::Zero)
        Start-Sleep -Milliseconds 150
        if($taskProcess.HasExited -or -not [PushSmokeInput]::IsWindow($taskMain)) { throw "The close error did not retain the $part choice." }
        Wait-Rejected { (Read-RejectedLog).Contains('MENU_ERROR') }
        if([System.IO.File]::ReadAllText($taskLocked.FullName) -ne $taskBefore) { throw 'A failed close changed the stored preferences.' }
        Capture-Rejected ("04-close-error-$part.png") $taskMain
        $taskLocked.Attributes=$taskLocked.Attributes -band (-bnot [System.IO.FileAttributes]::ReadOnly)
        Close-State
        switch($part) {
            'branches' { if((Read-State 'branches').filter_actions) { throw 'The close retry lost the filter choice.' } }
            'favorites' { if($null -ne (Read-State 'favorites').overrides.'refs/heads/main') { throw 'The close retry lost the favorite choice.' } }
            'branch-tree' { if(-not (Read-State 'branch-tree').remote) { throw 'The close retry lost the expanded group.' } }
        }
    }

    Start-Rejected 'state-submenu-error'
    Open-StateMenu
    Toggle-StateFilter
    Wait-Rejected { (Read-State 'branches').filter_actions }
    $taskLocked=State-File 'favorites'
    $taskLocked.Attributes=$taskLocked.Attributes -bor [System.IO.FileAttributes]::ReadOnly
    $taskMutations=[regex]::Matches((Read-RejectedLog),'STATE kind=Mutation').Count
    [PushSmokeInput]::Click($taskMain,390,254)
    [PushSmokeInput]::Key($taskMain,13)
    Wait-Rejected { (Read-RejectedLog).Contains('MENU_ERROR Cannot save favorite branches:') }
    Capture-Rejected '05-submenu-after-save-error.png' $taskMain
    $taskLocked.Attributes=$taskLocked.Attributes -band (-bnot [System.IO.FileAttributes]::ReadOnly)
    [PushSmokeInput]::Key($taskMain,13)
    Wait-Rejected { [regex]::Matches((Read-RejectedLog),'STATE kind=Mutation').Count -gt $taskMutations }
    Close-State

    Start-Rejected 'state-switch'
    Open-StateMenu
    [PushSmokeInput]::Click($taskMain,390,254)
    [PushSmokeInput]::Key($taskMain,27)
    [PushSmokeInput]::Click($taskMain,150,20)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::DirectKeys($taskMain,[int[]]@(36,40,40,40,13))
    Wait-Rejected { (Read-RejectedLog) -match 'STATE kind=Snapshot branch="master"' }
    if((Read-State 'favorites').overrides.'refs/heads/main' -ne $false) { throw 'Switching projects lost the pending favorite.' }
    [PushSmokeInput]::Click($taskMain,150,20)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::DirectKeys($taskMain,[int[]]@(36,40,40,40,13))
    Wait-Rejected {
        $snapshots=[regex]::Matches((Read-RejectedLog),'STATE kind=Snapshot branch="([^"]*)"')
        $projects=[regex]::Matches((Read-RejectedLog),'NAVIGATION branches=\d+ recent=\["([^"]*)"')
        $snapshots.Count -gt 0 -and $snapshots[-1].Groups[1].Value -eq 'main' -and $projects.Count -gt 0 -and $projects[-1].Groups[1].Value.EndsWith('/push-fixture')
    }
    Start-Sleep -Milliseconds 250
    Open-StateMenu
    Capture-Rejected '05-restored-after-switch.png' $taskMain
    if((Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $taskHead -or (Test-RejectedGit $taskRepo @('write-tree')) -ne $taskIndex -or [System.IO.File]::ReadAllText((Join-Path $taskRepo 'src\main.rs')) -ne $taskDirty) { throw 'Saving menu preferences changed Git content.' }
    $taskProcess.Refresh()
    [ordered]@{result='passed'; fixture=$taskFixture; rapid_clicks_are_retained=$true; top_level_groups_survive_restart=$true; immediate_close_flushes_filter=$true; immediate_close_flushes_favorites=$true; immediate_close_flushes_tree=$true; save_errors_keep_window_and_choices=$true; save_error_keeps_submenu_action=$true; retry_after_save_error=$true; switching_flushes_latest_choice=$true; git_content_unchanged=$true; working_set_mib=[Math]::Round($taskProcess.WorkingSet64/1MB,2); private_mib=[Math]::Round($taskProcess.PrivateMemorySize64/1MB,2)} | ConvertTo-Json | Set-Content $taskResult
    Get-Content $taskResult
} finally {
    if($taskLocked -and $taskLocked.Exists) { $taskLocked.Attributes=$taskLocked.Attributes -band (-bnot [System.IO.FileAttributes]::ReadOnly) }
    Stop-Rejected
}
