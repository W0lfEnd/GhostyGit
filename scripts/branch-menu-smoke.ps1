$ErrorActionPreference = 'Stop'
$taskRoot = Split-Path -Parent $PSScriptRoot
$taskFixture = Join-Path $taskRoot ('.references\branch-menu-' + [guid]::NewGuid().ToString('N'))
$taskArtifacts = Join-Path $taskRoot 'artifacts\branch-menu-smoke'
[System.IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
$taskMenu = (& python (Join-Path $PSScriptRoot 'create-menu-fixture.py') $taskFixture) | ConvertFrom-Json
if ($LASTEXITCODE -ne 0) { throw 'Cannot create the isolated menu fixture.' }
$taskRepo = $taskMenu.repo
$taskData = $taskMenu.data
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')
@'
import subprocess, sys
repo = sys.argv[1]
oid = subprocess.check_output(['git','-C',repo,'rev-parse','HEAD'],text=True).strip()
commands = ''.join(f'update refs/heads/zzz/{i:05} {oid}\n' for i in range(1200))
subprocess.run(['git','-C',repo,'update-ref','--stdin'],input=commands.encode('utf-8'),check=True,capture_output=True)
'@ | python - $taskRepo
if ($LASTEXITCODE -ne 0) { throw 'Cannot create the large branch list.' }
function Open-BranchMenu {
    [PushSmokeInput]::Click($taskMain,355,20)
    Start-Sleep -Milliseconds 200
}
function Set-BranchSearch([string] $Query) {
    [PushSmokeInput]::Key($taskMain,65,$false,$true)
    [PushSmokeInput]::Type($taskMain,$Query)
    Start-Sleep -Milliseconds 200
}
try {
    Start-Rejected 'branch-menu'
    Open-BranchMenu
    Wait-Rejected { (Read-RejectedLog).Contains('NAVIGATION branches=1205') }
    [PushSmokeInput]::Click($taskMain,676,66)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Key($taskMain,40)
    [PushSmokeInput]::Key($taskMain,13)
    Wait-Rejected { (Read-RejectedLog).Contains('grouped=false') }
    Capture-Rejected '01-large-menu.png' $taskMain
    Set-BranchSearch 'nwbr'
    Wait-Rejected { (Read-RejectedLog).Contains('actions=[false, true, false, false] rows=0 keys=1') }
    Capture-Rejected '02-action-search.png' $taskMain
    [PushSmokeInput]::Key($taskMain,13)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Type($taskMain,'search-action/ї')
    [PushSmokeInput]::Key($taskMain,13)
    Wait-Rejected { (Test-RejectedGit $taskRepo @('branch','--show-current')) -eq 'search-action/ї' }
    Start-Sleep -Milliseconds 300
    Open-BranchMenu
    Set-BranchSearch 'main'
    [PushSmokeInput]::Key($taskMain,13)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Key($taskMain,13)
    Wait-Rejected { (Test-RejectedGit $taskRepo @('branch','--show-current')) -eq 'main' }
    Start-Sleep -Milliseconds 300
    Open-BranchMenu
    Wait-Rejected { (Read-RejectedLog).Contains('NAVIGATION branches=1206') }
    Set-BranchSearch 'zzz/'
    [PushSmokeInput]::Key($taskMain,35,$false,$true)
    Wait-Rejected { (Read-RejectedLog) -match 'BRANCH_CURSOR Some\(Branch \{ index: \d+, row: 1200 \}\)' }
    Capture-Rejected '03-last-branch-visible.png' $taskMain
    [PushSmokeInput]::Key($taskMain,13)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Key($taskMain,37)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Key($taskMain,33)
    [PushSmokeInput]::Key($taskMain,34)
    [PushSmokeInput]::Key($taskMain,13)
    Start-Sleep -Milliseconds 150
    Capture-Rejected '04-last-branch-submenu.png' $taskMain
    [PushSmokeInput]::Key($taskMain,13)
    Wait-Rejected { (Test-RejectedGit $taskRepo @('branch','--show-current')) -eq 'zzz/01199' }
    Start-Sleep -Milliseconds 300
    Open-BranchMenu
    Capture-Rejected '05-before-settings.png' $taskMain
    # The controls stay at the default popup coordinates in this fixture.
    [PushSmokeInput]::Click($taskMain,676,66)
    Start-Sleep -Milliseconds 150
    Capture-Rejected '06-settings.png' $taskMain
    [PushSmokeInput]::Key($taskMain,13)
    Wait-Rejected { (Read-RejectedLog).Contains('BRANCH_MENU filter_actions=false') }
    Set-BranchSearch 'nwbr'
    Wait-Rejected { (Read-RejectedLog).Contains('actions=[true, true, true, true] rows=0 keys=0') }
    Capture-Rejected '07-actions-excluded.png' $taskMain
    [PushSmokeInput]::Key($taskMain,27)
    Open-BranchMenu
    $null=[PushSmokeInput]::SendMessageW($taskMain,0x200,[IntPtr]::Zero,[IntPtr](688+(582 -shl 16)))
    $null=[PushSmokeInput]::SendMessageW($taskMain,0x201,[IntPtr]1,[IntPtr](688+(582 -shl 16)))
    Start-Sleep -Milliseconds 150
    $null=[PushSmokeInput]::SendMessageW($taskMain,0x200,[IntPtr]1,[IntPtr](860+(700 -shl 16)))
    Start-Sleep -Milliseconds 150
    $null=[PushSmokeInput]::SendMessageW($taskMain,0x202,[IntPtr]::Zero,[IntPtr](860+(700 -shl 16)))
    Wait-Rejected { (Read-RejectedLog).Contains('BRANCH_SIZE Some') }
    Capture-Rejected '08-resized.png' $taskMain
    $taskSaved=Get-ChildItem -LiteralPath (Join-Path $taskData 'projects') -Filter '*.branches.json' | Select-Object -First 1
    Wait-Rejected { $saved=Get-Content -LiteralPath $taskSaved.FullName -Raw | ConvertFrom-Json; $null -ne $saved[1].size }
    $taskSettings=Get-Content -LiteralPath $taskSaved.FullName -Raw | ConvertFrom-Json
    if ($taskSettings[1].size[0] -lt 500 -or $taskSettings[1].size[1] -lt 600) { throw 'The branch popup did not resize.' }
    $taskWidth=$taskSettings[1].size[0]
    Stop-Rejected
    Start-Rejected 'branch-menu-restart'
    Open-BranchMenu
    Wait-Rejected { (Read-RejectedLog).Contains('BRANCH_MENU filter_actions=false') }
    Capture-Rejected '09-size-after-restart.png' $taskMain
    $taskRestoreX=[int](322+$taskWidth-58)
    [PushSmokeInput]::Click($taskMain,$taskRestoreX,66)
    Wait-Rejected { $saved=Get-Content -LiteralPath $taskSaved.FullName -Raw | ConvertFrom-Json; $null -eq $saved[1].size }
    Capture-Rejected '10-size-restored.png' $taskMain
    Set-BranchSearch 'Ї'
    Wait-Rejected { (Read-RejectedLog).Contains('rows=3 keys=2') }
    Capture-Rejected '11-unicode-after-restart.png' $taskMain
    [PushSmokeInput]::Key($taskMain,27)
    Open-BranchMenu
    [PushSmokeInput]::Click($taskMain,676,66)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Key($taskMain,13)
    Wait-Rejected { (Read-RejectedLog).Contains('BRANCH_MENU filter_actions=true') }
    $taskProcess.Refresh()
    [ordered]@{ result='passed'; fixture=$taskFixture; branches=1206; action_search=$true; keyboard_scroll=$true; last_branch_checkout=$true; submenu_left_restores_selection=$true; action_filter_persists=$true; popup_resize_persists=$true; restore_default_size=$true; unicode_search=$true; working_set_mib=[Math]::Round($taskProcess.WorkingSet64/1MB,2); private_mib=[Math]::Round($taskProcess.PrivateMemorySize64/1MB,2) } | ConvertTo-Json | Set-Content (Join-Path $taskArtifacts 'result.json')
    Get-Content (Join-Path $taskArtifacts 'result.json')
} finally { Stop-Rejected }
