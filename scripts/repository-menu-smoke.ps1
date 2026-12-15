$ErrorActionPreference = 'Stop'
$taskRoot=Split-Path -Parent $PSScriptRoot
$taskFixture=Join-Path $taskRoot ('.references\repository-menu-' + [guid]::NewGuid().ToString('N'))
$taskArtifacts=Join-Path $taskRoot 'artifacts\repository-menu-smoke'
[System.IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
$taskResult=Join-Path $taskArtifacts 'result.json'
if(Test-Path -LiteralPath $taskResult) { Remove-Item -LiteralPath $taskResult }
$taskMenu=(& python (Join-Path $PSScriptRoot 'create-menu-fixture.py') $taskFixture) | ConvertFrom-Json
if($LASTEXITCODE -ne 0) { throw 'Cannot create the isolated repository fixture.' }
$taskRepo=$taskMenu.repo
$taskData=$taskMenu.data
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')
function Wait-CurrentProject([string] $Name) {
    Wait-Rejected {
        $projects=[regex]::Matches((Read-RejectedLog),'NAVIGATION branches=\d+ recent=\["([^"]*)"')
        $projects.Count -gt 0 -and $projects[-1].Groups[1].Value.EndsWith('/'+$Name) -and
            (Find-Rejected "$Name — GhostyGit") -eq $taskMain
    }
}
function Write-ProjectOrder([string[]] $Paths) {
    $projects=@($Paths | ForEach-Object { [ordered]@{path=$_;name=(Split-Path -Leaf $_);branch='master'} })
    [IO.File]::WriteAllText((Join-Path $taskData 'recent-projects.json'),(ConvertTo-Json -InputObject $projects))
}
function Open-ProjectMenu {
    $before=[regex]::Matches((Read-RejectedLog),'REPOSITORIES refreshed ').Count
    [PushSmokeInput]::Click($taskMain,150,20)
    Wait-Rejected { [regex]::Matches((Read-RejectedLog),'REPOSITORIES refreshed ').Count -gt $before }
    Start-Sleep -Milliseconds 150
}
try {
    Start-Rejected 'repository-menu'
    for($cycle=0;$cycle -lt 4;$cycle++) {
        Open-ProjectMenu
        [PushSmokeInput]::DirectKeys($taskMain,[int[]]@(36,40,40,40,13))
        $taskBranch=if($cycle%2 -eq 0){'master'}else{'main'}
        $taskProject=if($cycle%2 -eq 0){'visual-fixture'}else{'push-fixture'}
        Wait-Rejected {
            $states=[regex]::Matches((Read-RejectedLog),'STATE kind=Snapshot branch="([^"]*)"')
            $states.Count -gt 0 -and $states[-1].Groups[1].Value -eq $taskBranch -and
                (Find-Rejected "$taskProject — GhostyGit") -eq $taskMain
        }
    }
    Wait-Rejected {
        $projects=[regex]::Matches((Read-RejectedLog),'NAVIGATION branches=\d+ recent=\["([^"]*)"')
        $projects.Count -gt 0 -and $projects[-1].Groups[1].Value.EndsWith('/push-fixture')
    }
    Capture-Rejected 'restored-main-project.png' $taskMain
    $taskHead=Test-RejectedGit $taskRepo @('rev-parse','HEAD')
    $taskIndex=Test-RejectedGit $taskRepo @('write-tree')
    $taskDirty=[IO.File]::ReadAllText((Join-Path $taskRepo 'src/main.rs'))
    Write-ProjectOrder @($taskRepo,$taskMenu.other,$taskMenu.reference)
    Open-ProjectMenu
    [PushSmokeInput]::DirectKeys($taskMain,[int[]]@(36,40,40,40))
    Write-ProjectOrder @($taskRepo,$taskMenu.reference,$taskMenu.other)
    $taskRefreshCount=[regex]::Matches((Read-RejectedLog),'REPOSITORIES refreshed ').Count
    $null=Test-RejectedGit $taskRepo @('switch','-c','menu-refresh')
    Wait-Rejected {
        $updates=[regex]::Matches((Read-RejectedLog),'REPOSITORIES refreshed cursor=(\d+) selected="([^"]*)"')
        $updates.Count -gt $taskRefreshCount -and $updates[-1].Groups[1].Value -eq '4' -and $updates[-1].Groups[2].Value.EndsWith('visual-fixture')
    }
    Capture-Rejected '01-selection-survives-reorder.png' $taskMain
    [PushSmokeInput]::DirectKeys($taskMain,[int[]]@(13))
    Wait-CurrentProject 'visual-fixture'
    Open-ProjectMenu
    [PushSmokeInput]::Click($taskMain,180,280)
    Wait-CurrentProject 'push-fixture'
    Write-ProjectOrder @($taskRepo,$taskMenu.other,$taskMenu.reference)
    Open-ProjectMenu
    [PushSmokeInput]::DirectKeys($taskMain,[int[]]@(36,40,40,40))
    Write-ProjectOrder @($taskRepo,$taskMenu.reference)
    $taskRefreshCount=[regex]::Matches((Read-RejectedLog),'REPOSITORIES refreshed ').Count
    $null=Test-RejectedGit $taskRepo @('switch','main')
    Wait-Rejected {
        $updates=[regex]::Matches((Read-RejectedLog),'REPOSITORIES refreshed cursor=(\d+) selected="([^"]*)"')
        $updates.Count -gt $taskRefreshCount -and $updates[-1].Groups[1].Value -eq '2' -and $updates[-1].Groups[2].Value.EndsWith('visual-fixture')
    }
    Capture-Rejected '02-removed-selection-uses-current.png' $taskMain
    [PushSmokeInput]::DirectKeys($taskMain,[int[]]@(13))
    Start-Sleep -Milliseconds 150
    Open-ProjectMenu
    [PushSmokeInput]::Click($taskMain,180,280)
    Wait-CurrentProject 'rebased'
    Open-ProjectMenu
    [PushSmokeInput]::Click($taskMain,180,280)
    Wait-CurrentProject 'push-fixture'
    Capture-Rejected '03-mouse-restored-project.png' $taskMain
    if((Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $taskHead -or (Test-RejectedGit $taskRepo @('write-tree')) -ne $taskIndex -or [IO.File]::ReadAllText((Join-Path $taskRepo 'src/main.rs')) -ne $taskDirty){throw 'Project navigation changed Git content.'}
    [ordered]@{result='passed';fixture=$taskFixture;keyboard_switch_cycles=4;current_project_restored=$true;mouse_opens_keyboard_selects=$true;reordered_selection_keeps_project=$true;removed_selection_uses_current=$true;mouse_switches_by_project_path=$true;git_content_unchanged=$true} | ConvertTo-Json | Set-Content $taskResult
    Get-Content $taskResult
} finally { Stop-Rejected }
