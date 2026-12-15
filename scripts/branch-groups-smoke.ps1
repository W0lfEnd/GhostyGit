$ErrorActionPreference = 'Stop'
$taskRoot = Split-Path -Parent $PSScriptRoot
$taskFixture = Join-Path $taskRoot ('.references\branch-groups-' + [guid]::NewGuid().ToString('N'))
$taskArtifacts = Join-Path $taskRoot 'artifacts\branch-groups-smoke'
[System.IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
$taskResult=Join-Path $taskArtifacts 'result.json'
if(Test-Path -LiteralPath $taskResult) { Remove-Item -LiteralPath $taskResult }
$taskMenu = (& python (Join-Path $PSScriptRoot 'create-menu-fixture.py') $taskFixture) | ConvertFrom-Json
if ($LASTEXITCODE -ne 0) { throw 'Cannot create the isolated branch fixture.' }
$taskRepo = $taskMenu.repo
$taskData = $taskMenu.data
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')
foreach($name in @('alpha','beta','feature/nested/two10','feature/nested/two2')) {
    $null=Test-RejectedGit $taskRepo @('branch',$name)
}
$taskHead=Test-RejectedGit $taskRepo @('rev-parse','HEAD')
$taskIndex=Test-RejectedGit $taskRepo @('write-tree')
$taskDirty=[System.IO.File]::ReadAllText((Join-Path $taskRepo 'src\main.rs'))
function Open-GroupsMenu {
    [PushSmokeInput]::Click($taskMain,355,20)
    Start-Sleep -Milliseconds 200
}
function Search-Groups([string] $Query) {
    [PushSmokeInput]::Key($taskMain,65,$false,$true)
    [PushSmokeInput]::Type($taskMain,$Query)
    Start-Sleep -Milliseconds 200
}
function Read-GroupsFavorites {
    if(-not (Test-Path -LiteralPath (Join-Path $taskData 'projects'))) { return $null }
    $path=Get-ChildItem -LiteralPath (Join-Path $taskData 'projects') -Filter '*.favorites.json' | Select-Object -First 1
    if(-not $path){return $null}
    return (Get-Content -LiteralPath $path.FullName -Raw | ConvertFrom-Json)[1].overrides
}
try {
    Start-Rejected 'branch-groups'
    Open-GroupsMenu
    Wait-Rejected { (Read-RejectedLog).Contains('grouped=true') }
    Capture-Rejected '01-grouped-default.png' $taskMain
    [PushSmokeInput]::Click($taskMain,390,254)
    Wait-Rejected { $saved=Read-GroupsFavorites; $saved -and $saved.'refs/heads/main' -eq $false }
    Capture-Rejected '02-default-favorite-excluded.png' $taskMain
    [PushSmokeInput]::Key($taskMain,40)
    [PushSmokeInput]::DirectKeys($taskMain,[int[]]@(39,39,39,39))
    Capture-Rejected '03-keyboard-opens-nested-path.png' $taskMain
    [PushSmokeInput]::Key($taskMain,13)
    Start-Sleep -Milliseconds 150
    Capture-Rejected '04-nested-branch-submenu.png' $taskMain
    [PushSmokeInput]::Key($taskMain,37)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Click($taskMain,440,302)
    Capture-Rejected '04b-collapsed-folder.png' $taskMain
    [PushSmokeInput]::Key($taskMain,13)
    if((Test-RejectedGit $taskRepo @('branch','--show-current')) -ne 'main') { throw 'Enter on a folder changed the current branch.' }
    [PushSmokeInput]::Key($taskMain,40)
    Capture-Rejected '04c-keyboard-reveals-folder.png' $taskMain
    [PushSmokeInput]::Key($taskMain,13)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Key($taskMain,37)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Key($taskMain,35,$false,$true)
    [PushSmokeInput]::DirectKeys($taskMain,[int[]]@(39,39,39,39))
    Capture-Rejected '04d-keyboard-reveals-remote.png' $taskMain
    [PushSmokeInput]::Key($taskMain,13)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Key($taskMain,37)
    Start-Sleep -Milliseconds 150
    Search-Groups 'feature/nested/two2'
    Capture-Rejected '05-filtered-nested-path.png' $taskMain
    [PushSmokeInput]::Click($taskMain,426,172)
    Wait-Rejected { $saved=Read-GroupsFavorites; $saved -and $saved.'refs/heads/feature/nested/two2' -eq $true }
    Capture-Rejected '06-nested-favorite.png' $taskMain
    if((Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $taskHead -or (Test-RejectedGit $taskRepo @('write-tree')) -ne $taskIndex -or [System.IO.File]::ReadAllText((Join-Path $taskRepo 'src\main.rs')) -ne $taskDirty) { throw 'A favorite changed repository content.' }
    $taskSaved=Get-ChildItem -LiteralPath (Join-Path $taskData 'projects') -Filter '*.favorites.json' | Select-Object -First 1
    $taskBefore=[System.IO.File]::ReadAllText($taskSaved.FullName)
    $taskSaved.Attributes=$taskSaved.Attributes -bor [System.IO.FileAttributes]::ReadOnly
    [PushSmokeInput]::Click($taskMain,426,172)
    Wait-Rejected { (Read-RejectedLog).Contains('Cannot save favorite branches:') }
    if([System.IO.File]::ReadAllText($taskSaved.FullName) -ne $taskBefore) { throw 'A failed favorite save changed the stored choices.' }
    Capture-Rejected '07-favorite-save-error.png' $taskMain
    $taskSaved.Attributes=$taskSaved.Attributes -band (-bnot [System.IO.FileAttributes]::ReadOnly)
    $taskSlowHook=Join-Path $taskRepo '.git/hooks/favorite-slow-monitor'
    $taskHookText=@'
#!/bin/sh
printf started > "$(dirname "$0")/favorite-read-started"
sleep 2
printf 'favorite-test\0'
'@
    [System.IO.File]::WriteAllText($taskSlowHook,($taskHookText.Replace("`r`n","`n")+"`n"),[System.Text.UTF8Encoding]::new($false))
    $null=Test-RejectedGit $taskRepo @('config','core.fsmonitorHookVersion','2')
    $null=Test-RejectedGit $taskRepo @('config','core.fsmonitor','.git/hooks/favorite-slow-monitor')
    Wait-Rejected { Test-Path -LiteralPath (Join-Path $taskRepo '.git/hooks/favorite-read-started') }
    [PushSmokeInput]::Click($taskMain,426,172)
    [PushSmokeInput]::Key($taskMain,13)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Key($taskMain,13)
    Wait-Rejected { (Test-RejectedGit $taskRepo @('branch','--show-current')) -eq 'feature/nested/two2' }
    $null=Test-RejectedGit $taskRepo @('config','--unset','core.fsmonitor')
    $null=Test-RejectedGit $taskRepo @('config','--unset','core.fsmonitorHookVersion')
    Start-Sleep -Milliseconds 350
    Open-GroupsMenu
    Search-Groups 'feature/nested/two2'
    [PushSmokeInput]::Click($taskMain,426,172)
    Wait-Rejected { $saved=Read-GroupsFavorites; $saved -and $saved.'refs/heads/feature/nested/two2' -eq $true }
    Capture-Rejected '07b-favorite-after-queued-checkout.png' $taskMain
    [PushSmokeInput]::Key($taskMain,27)
    Open-GroupsMenu
    [PushSmokeInput]::Click($taskMain,676,66)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Key($taskMain,40)
    [PushSmokeInput]::Key($taskMain,13)
    Wait-Rejected { $path=Get-ChildItem -LiteralPath (Join-Path $taskData 'projects') -Filter '*.branches.json' | Select-Object -First 1; $path -and -not (Get-Content -LiteralPath $path.FullName -Raw | ConvertFrom-Json)[1].group_by_directory }
    Capture-Rejected '08-flat-setting.png' $taskMain
    Stop-Rejected
    Start-Rejected 'branch-groups-restart'
    Open-GroupsMenu
    Wait-Rejected { (Read-RejectedLog).Contains('grouped=false') }
    Search-Groups 'feature/nested/two2'
    Capture-Rejected '09-favorites-after-restart.png' $taskMain
    $taskMutations=[regex]::Matches((Read-RejectedLog),'STATE kind=Mutation').Count
    [PushSmokeInput]::Key($taskMain,13)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Key($taskMain,13)
    Wait-Rejected { (Test-RejectedGit $taskRepo @('branch','--show-current')) -eq 'feature/nested/two2' }
    Wait-Rejected { [regex]::Matches((Read-RejectedLog),'STATE kind=Mutation').Count -gt $taskMutations }
    Start-Sleep -Milliseconds 300
    Open-GroupsMenu
    [PushSmokeInput]::Click($taskMain,676,66)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Key($taskMain,40)
    [PushSmokeInput]::Key($taskMain,13)
    Wait-Rejected { (Read-RejectedLog).Contains('grouped=true') }
    Capture-Rejected '10-current-nested-path.png' $taskMain
    $taskProcess.Refresh()
    [ordered]@{ result='passed'; fixture=$taskFixture; grouped_default=$true; default_favorite_exclusion=$true; nested_favorite=$true; favorite_save_error_keeps_file=$true; favorite_write_survives_queued_checkout=$true; favorites_survive_restart=$true; grouping_survives_restart=$true; nested_checkout=$true; mouse_collapse_and_keyboard_reveal=$true; remote_keyboard_reveal=$true; favorites_keep_head_index_and_working_files=$true; working_set_mib=[Math]::Round($taskProcess.WorkingSet64/1MB,2); private_mib=[Math]::Round($taskProcess.PrivateMemorySize64/1MB,2) } | ConvertTo-Json | Set-Content (Join-Path $taskArtifacts 'result.json')
    Get-Content (Join-Path $taskArtifacts 'result.json')
} finally {
    if($taskSaved -and $taskSaved.Exists) { $taskSaved.Attributes=$taskSaved.Attributes -band (-bnot [System.IO.FileAttributes]::ReadOnly) }
    Stop-Rejected
}
