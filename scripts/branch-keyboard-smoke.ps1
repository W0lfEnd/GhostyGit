$ErrorActionPreference='Stop'
$taskRoot=Split-Path -Parent $PSScriptRoot
$taskFixture=Join-Path $taskRoot ('.references\branch-keyboard-' + [guid]::NewGuid().ToString('N'))
$taskArtifacts=Join-Path $taskRoot 'artifacts\branch-keyboard-smoke'
[IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
$taskResult=Join-Path $taskArtifacts 'result.json'
if(Test-Path -LiteralPath $taskResult){Remove-Item -LiteralPath $taskResult}
$taskMenu=(& python (Join-Path $PSScriptRoot 'create-menu-fixture.py') $taskFixture) | ConvertFrom-Json
if($LASTEXITCODE -ne 0){throw 'Cannot create the isolated keyboard fixture.'}
$taskRepo=$taskMenu.repo
$taskData=$taskMenu.data
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')
foreach($name in @('feature/nested/two2','feature/nested/two10')){$null=Test-RejectedGit $taskRepo @('branch',$name)}
$taskHead=Test-RejectedGit $taskRepo @('rev-parse','HEAD')
$taskIndex=Test-RejectedGit $taskRepo @('write-tree')
$taskDirty=[IO.File]::ReadAllText((Join-Path $taskRepo 'src/main.rs'))
function Tree-Value {
    $matches=[regex]::Matches((Read-RejectedLog),'TREE_SELECTION value="([^"]*)"')
    if($matches.Count -gt 0){return $matches[-1].Groups[1].Value}
    return ''
}
function Tree-Key([int]$Key,[string]$Value) {
    $before=[regex]::Matches((Read-RejectedLog),'TREE_SELECTION value=').Count
    [PushSmokeInput]::DirectKeys($taskMain,[int[]]@($Key))
    Wait-Rejected { [regex]::Matches((Read-RejectedLog),'TREE_SELECTION value=').Count -gt $before -and (Tree-Value) -eq $Value }
}
function Tree-Search([string]$Value,[bool]$Field) {
    Wait-Rejected {
        $queries=[regex]::Matches((Read-RejectedLog),'TREE_SEARCH query="([^"]*)" field=(true|false)')
        $queries.Count -gt 0 -and $queries[-1].Groups[1].Value -eq $Value -and $queries[-1].Groups[2].Value -eq $Field.ToString().ToLowerInvariant()
    }
}
try {
    Start-Rejected 'branch-keyboard'
    [PushSmokeInput]::Click($taskMain,355,20)
    Wait-Rejected { (Tree-Value) -eq 'refs/heads/main' }
    Tree-Key 40 'refs/heads/feature'
    Capture-Rejected '01-folder-selected.png' $taskMain
    Tree-Key 39 'refs/heads/feature'
    Tree-Key 39 'refs/heads/feature/nested'
    Tree-Key 39 'refs/heads/feature/nested'
    Tree-Key 39 'refs/heads/feature/nested/two2'
    [PushSmokeInput]::DirectKeys($taskMain,[int[]]@(39))
    Start-Sleep -Milliseconds 150
    Capture-Rejected '02-right-opens-submenu.png' $taskMain
    Tree-Key 27 'refs/heads/feature/nested/two2'
    Tree-Key 37 'refs/heads/feature/nested'
    Tree-Key 37 'refs/heads/feature/nested'
    Tree-Key 13 'refs/heads/feature/nested'
    Tree-Key 13 'refs/heads/feature/nested'
    Tree-Key 37 'refs/heads/feature'
    Tree-Key 37 'refs/heads/feature'
    Tree-Key 37 'Local'
    Tree-Key 37 'Local'
    Tree-Key 39 'Local'
    Tree-Key 39 'refs/heads/main'
    Tree-Key 35 'Remote'
    Tree-Key 39 'Remote'
    Tree-Key 39 'refs/remotes/origin'
    Tree-Key 39 'refs/remotes/origin'
    Tree-Key 39 'refs/remotes/origin/main'
    Capture-Rejected '03-remote-navigation.png' $taskMain
    Tree-Key 36 'Commit…'
    [PushSmokeInput]::DirectKeys($taskMain,[int[]]@(39))
    Tree-Key 40 'New Branch…'
    Capture-Rejected '04-right-keeps-final-action.png' $taskMain
    [PushSmokeInput]::Type($taskMain,'feature/nested/two')
    Tree-Search 'feature/nested/two' $false
    Wait-Rejected { (Tree-Value) -eq 'refs/heads/feature/nested/two2' }
    Tree-Key 40 'refs/heads/feature/nested/two10'
    Tree-Key 38 'refs/heads/feature/nested/two2'
    Tree-Key 37 'refs/heads/feature/nested'
    Tree-Key 38 'refs/heads/feature/nested/two10'
    Capture-Rejected '05-search-skips-folders.png' $taskMain
    [PushSmokeInput]::Click($taskMain,450,65)
    [PushSmokeInput]::DirectKeys($taskMain,[int[]]@(36))
    [PushSmokeInput]::Type($taskMain,'m')
    Tree-Search 'mfeature/nested/two' $true
    [PushSmokeInput]::Key($taskMain,65,$false,$true)
    [PushSmokeInput]::Type($taskMain,'feature/nested/two')
    Tree-Search 'feature/nested/two' $true
    Tree-Key 40 'refs/heads/feature/nested/two10'
    [PushSmokeInput]::Key($taskMain,70,$false,$true)
    [PushSmokeInput]::DirectKeys($taskMain,[int[]]@(36))
    [PushSmokeInput]::Type($taskMain,'x')
    Tree-Search 'xfeature/nested/two' $true
    [PushSmokeInput]::DirectKeys($taskMain,[int[]]@(37))
    [PushSmokeInput]::Type($taskMain,'y')
    Tree-Search 'yxfeature/nested/two' $true
    [PushSmokeInput]::Key($taskMain,65,$false,$true)
    [PushSmokeInput]::Type($taskMain,'feature/nested/two')
    Tree-Search 'feature/nested/two' $true
    [PushSmokeInput]::DirectKeys($taskMain,[int[]]@(36))
    Tree-Key 40 'refs/heads/feature/nested/two10'
    [PushSmokeInput]::Type($taskMain,'1')
    Tree-Search 'feature/nested/two1' $false
    Wait-Rejected { (Tree-Value) -eq 'refs/heads/feature/nested/two10' }
    [PushSmokeInput]::DirectKeys($taskMain,[int[]]@(39))
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Click($taskMain,676,66)
    Start-Sleep -Milliseconds 150
    Tree-Key 27 'refs/heads/feature/nested/two10'
    Tree-Key 37 'refs/heads/feature/nested'
    [PushSmokeInput]::Click($taskMain,676,66)
    Start-Sleep -Milliseconds 150
    $taskMenuMoves=[regex]::Matches((Read-RejectedLog),'MENU_CURSOR settings=true cursor=1').Count
    [PushSmokeInput]::DirectKeys($taskMain,[int[]]@(40))
    Wait-Rejected { [regex]::Matches((Read-RejectedLog),'MENU_CURSOR settings=true cursor=1').Count -gt $taskMenuMoves }
    [PushSmokeInput]::DirectKeys($taskMain,[int[]]@(38))
    Wait-Rejected { $moves=[regex]::Matches((Read-RejectedLog),'MENU_CURSOR settings=true cursor=(\d+)'); $moves.Count -gt 0 -and $moves[-1].Groups[1].Value -eq '0' }
    Tree-Key 27 'refs/heads/feature/nested'
    Capture-Rejected '06-settings-return-to-selection.png' $taskMain
    [PushSmokeInput]::DirectKeys($taskMain,[int[]]@(27))
    [PushSmokeInput]::Click($taskMain,355,20)
    Wait-Rejected { (Tree-Value) -eq 'refs/heads/main' }
    Tree-Key 40 'refs/heads/feature'
    Tree-Key 39 'refs/heads/feature/nested'
    $null=Test-RejectedGit $taskRepo @('branch','aaa/branch')
    Wait-Rejected { (Read-RejectedLog).Contains('NAVIGATION branches=8') -and (Tree-Value) -eq 'refs/heads/feature/nested' }
    Capture-Rejected '07-folder-survives-ref-refresh.png' $taskMain
    Tree-Key 39 'refs/heads/feature/nested'
    Tree-Key 39 'refs/heads/feature/nested/two2'
    [PushSmokeInput]::DirectKeys($taskMain,[int[]]@(13))
    Start-Sleep -Milliseconds 150
    Tree-Key 37 'refs/heads/feature/nested/two2'
    Tree-Key 40 'refs/heads/feature/nested/two10'
    [PushSmokeInput]::DirectKeys($taskMain,[int[]]@(27))
    [PushSmokeInput]::Click($taskMain,355,20)
    Wait-Rejected { (Tree-Value) -eq 'refs/heads/main' }
    Tree-Key 40 'refs/heads/aaa'
    Tree-Key 40 'refs/heads/feature'
    Tree-Key 37 'refs/heads/feature'
    Wait-Rejected { $path=Get-ChildItem -LiteralPath (Join-Path $taskData 'projects') -Filter '*.branch-tree.json' | Select-Object -First 1; $path -and (Get-Content -LiteralPath $path.FullName -Raw | ConvertFrom-Json)[1].folders -notcontains 'refs/heads/feature' }
    $taskLockedTree=Get-ChildItem -LiteralPath (Join-Path $taskData 'projects') -Filter '*.branch-tree.json' | Select-Object -First 1
    $taskLockedTree.Attributes=$taskLockedTree.Attributes -bor [IO.FileAttributes]::ReadOnly
    [PushSmokeInput]::DirectKeys($taskMain,[int[]]@(39,39))
    Wait-Rejected { (Read-RejectedLog).Contains('Cannot save the branch tree state:') -and (Tree-Value) -eq 'refs/heads/main' }
    Capture-Rejected '08-valid-selection-after-save-error.png' $taskMain
    $taskLockedTree.Attributes=$taskLockedTree.Attributes -band (-bnot [IO.FileAttributes]::ReadOnly)
    [PushSmokeInput]::Key($taskMain,65,$false,$true)
    [PushSmokeInput]::Type($taskMain,'feature/nested/two')
    Tree-Search 'feature/nested/two' $false
    Wait-Rejected { (Tree-Value) -eq 'refs/heads/feature/nested/two2' }
    Tree-Key 37 'refs/heads/feature/nested'
    [PushSmokeInput]::DirectKeys($taskMain,[int[]]@(27))
    [PushSmokeInput]::Click($taskMain,150,20)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::DirectKeys($taskMain,[int[]]@(40))
    Wait-Rejected { $moves=[regex]::Matches((Read-RejectedLog),'REPOSITORIES move previous=\d+ delta=1 cursor=(\d+)'); $moves.Count -gt 0 -and $moves[-1].Groups[1].Value -eq '3' }
    Capture-Rejected '09-project-menu-after-tree-search.png' $taskMain
    if((Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $taskHead -or (Test-RejectedGit $taskRepo @('write-tree')) -ne $taskIndex -or [IO.File]::ReadAllText((Join-Path $taskRepo 'src/main.rs')) -ne $taskDirty){throw 'Keyboard navigation changed Git content.'}
    $taskProcess.Refresh()
    [ordered]@{result='passed'; fixture=$taskFixture; normal_navigation_visits_folders=$true; left_right_expand_collapse_parent_child=$true; enter_toggles_folder=$true; right_opens_only_submenus=$true; escape_returns_to_parent=$true; filtered_navigation_skips_folders=$true; ctrl_f_and_mouse_use_text_editing=$true; typing_after_tree_navigation_appends=$true; settings_restore_selection=$true; menus_keep_separate_navigation=$true; ref_refresh_keeps_folder_identity=$true; failed_tree_save_keeps_valid_selection=$true; git_content_unchanged=$true; working_set_mib=[Math]::Round($taskProcess.WorkingSet64/1MB,2); private_mib=[Math]::Round($taskProcess.PrivateMemorySize64/1MB,2)} | ConvertTo-Json | Set-Content -LiteralPath $taskResult
    Get-Content -LiteralPath $taskResult
} finally {
    if($taskLockedTree -and $taskLockedTree.Exists){$taskLockedTree.Attributes=$taskLockedTree.Attributes -band (-bnot [IO.FileAttributes]::ReadOnly)}
    Stop-Rejected
}
