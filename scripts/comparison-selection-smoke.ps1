$ErrorActionPreference='Stop'
$taskRoot=Split-Path -Parent $PSScriptRoot
$taskFixture=Join-Path $taskRoot ('.references\comparison-selection-' + [guid]::NewGuid().ToString('N'))
$taskArtifacts=Join-Path $taskRoot 'artifacts\comparison-selection-smoke'
[IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
$taskResult=Join-Path $taskArtifacts 'result.json'
if(Test-Path -LiteralPath $taskResult){Remove-Item -LiteralPath $taskResult}
$taskMenu=(& python (Join-Path $PSScriptRoot 'create-menu-fixture.py') $taskFixture --all-refs) | ConvertFrom-Json
if($LASTEXITCODE -ne 0){throw 'Cannot create the comparison selection fixture.'}
$taskRepo=$taskMenu.repo
$taskData=$taskMenu.data
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')
$null=Test-RejectedGit $taskRepo @('restore','--worktree','--','src/main.rs')
[IO.Directory]::CreateDirectory((Join-Path $taskRepo 'group')) | Out-Null
foreach($name in @('a','b','c','old')){[IO.File]::WriteAllText((Join-Path $taskRepo "group/$name.txt"),("base $name`n"*12))}
[IO.File]::WriteAllText((Join-Path $taskRepo 'z.txt'),"base z`n")
$null=Test-RejectedGit $taskRepo @('add','--','group','z.txt')
$null=Test-RejectedGit $taskRepo @('commit','-m','Selection base')
$null=Test-RejectedGit $taskRepo @('switch','-c','selection-feature')
[IO.Directory]::CreateDirectory((Join-Path $taskRepo 'other')) | Out-Null
$null=Test-RejectedGit $taskRepo @('mv','group/old.txt','other/new.txt')
foreach($name in @('a','b','c')){[IO.File]::WriteAllText((Join-Path $taskRepo "group/$name.txt"),("reference $name`n"*12))}
[IO.File]::WriteAllText((Join-Path $taskRepo 'z.txt'),"reference z`n")
$null=Test-RejectedGit $taskRepo @('add','--','group','z.txt')
$null=Test-RejectedGit $taskRepo @('commit','-m','Selection source')
$null=Test-RejectedGit $taskRepo @('switch','main')
[IO.File]::WriteAllText((Join-Path $taskRepo 'group/a.txt'),"staged a`n")
$null=Test-RejectedGit $taskRepo @('add','--','group/a.txt')
[IO.File]::WriteAllText((Join-Path $taskRepo 'group/a.txt'),"working a`n")
[IO.File]::WriteAllText((Join-Path $taskRepo 'untracked.txt'),"untracked`n")
$taskHead=Test-RejectedGit $taskRepo @('rev-parse','HEAD')
$taskIndex=[Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index')))
$taskObjects=Test-RejectedGit $taskRepo @('count-objects','-v')
$taskWork=@{}
foreach($path in @('group/a.txt','group/b.txt','group/c.txt','group/old.txt','z.txt','untracked.txt')){$taskWork[$path]=[IO.File]::ReadAllText((Join-Path $taskRepo $path))}
function Event-Count([string]$Pattern){return [regex]::Matches((Read-RejectedLog),$Pattern).Count}
function Last-Selection {
    $events=[regex]::Matches((Read-RejectedLog),'COMPARISON_SELECTION cursor=(\d+) rows=(\d+) ranges=(\[[^\r\n]*?\]) files=(\d+) ids=(\[[^\r\n]*?\]) preview=(Some\((\d+)\)|None)')
    if($events.Count -eq 0){return $null}
    return $events[-1]
}
function Wait-Selection([int]$Count,[string]$Ids='',[int]$Cursor=-1) {
    Wait-Rejected {
        $event=Last-Selection
        $event -and [int]$event.Groups[4].Value -eq $Count -and ($Ids -eq '' -or $event.Groups[5].Value -eq $Ids) -and ($Cursor -lt 0 -or [int]$event.Groups[1].Value -eq $Cursor)
    }
}
function Last-Diff { return [string]([regex]::Matches((Read-RejectedLog),'COMPARISON_DIFF [^\r\n]*') | Select-Object -Last 1).Value }
function Wait-Diff([string]$Path,[bool]$Swapped=$false) {
    Wait-Rejected { (Last-Diff).Contains('swapped='+$Swapped.ToString().ToLowerInvariant()) -and (Last-Diff).Replace('\\','/').Contains('path=Some("'+$Path+'") error=false status="') -and (Last-Diff) -match 'status="\d+ differences"' }
}
function Click-Row([int]$Row,[bool]$Shift=$false,[bool]$Control=$false) {
    [PushSmokeInput]::ClickModified($taskMain,150,(220+$Row*24),$Shift,$Control)
    Start-Sleep -Milliseconds 180
}
function No-Patch([scriptblock]$Action) {
    Start-Sleep -Milliseconds 250
    $before=Event-Count 'COMPARISON_PATCH '
    & $Action
    Start-Sleep -Milliseconds 500
    if((Event-Count 'COMPARISON_PATCH ') -ne $before){throw 'An unchanged preview triggered a new Git diff.'}
}
function Swap-Selection([bool]$Swapped) {
    $before=Event-Count 'COMPARISON_PATCH '
    [PushSmokeInput]::Click($taskMain,120,155)
    Wait-Rejected { (Event-Count 'COMPARISON_PATCH ') -gt $before -and (Last-Diff).StartsWith('COMPARISON_DIFF swapped='+$Swapped.ToString().ToLowerInvariant()) }
    Start-Sleep -Milliseconds 200
}
try {
    Start-Rejected 'comparison-selection'
    [PushSmokeInput]::Click($taskMain,355,20)
    Start-Sleep -Milliseconds 200
    [PushSmokeInput]::Key($taskMain,65,$false,$true)
    [PushSmokeInput]::Type($taskMain,'selection-feature')
    Wait-Rejected {(Read-RejectedLog).Contains('TREE_SELECTION value="refs/heads/selection-feature"')}
    [PushSmokeInput]::DirectKeys($taskMain,[int[]]@(36,13))
    Start-Sleep -Milliseconds 200
    [PushSmokeInput]::DirectKeys($taskMain,[int[]]@(36,40,40,40,13))
    Wait-Rejected { (Read-RejectedLog).Contains('COMPARISON source=') }
    Wait-Diff 'group/a.txt'
    Wait-Selection 1 '[0]'
    Capture-Rejected '01-initial.png' $taskMain
    No-Patch { Click-Row 3 $false $true; Wait-Selection 2 '[0, 2]' }
    Capture-Rejected '02-control-disjoint.png' $taskMain
    Click-Row 1
    No-Patch { Click-Row 3 $true; Wait-Selection 3 '[0, 1, 2]' }
    Capture-Rejected '03-shift-range.png' $taskMain
    No-Patch { Click-Row 2 $false $true; Wait-Selection 2 '[0, 2]' }
    No-Patch { [PushSmokeInput]::Key($taskMain,40,$false,$true); Wait-Selection 2 '[0, 2]' 3 }
    Capture-Rejected '04-control-lead-keeps-selection.png' $taskMain
    No-Patch { [PushSmokeInput]::Key($taskMain,32,$false,$true); Wait-Selection 1 '[0]' }
    Click-Row 1
    [PushSmokeInput]::Key($taskMain,40,$true)
    Wait-Selection 2 '[0, 1]'
    [PushSmokeInput]::Key($taskMain,40,$true,$true)
    Wait-Selection 3 '[0, 1, 2]'
    Capture-Rejected '05-keyboard-range.png' $taskMain
    Click-Row 4
    Wait-Selection 1 '[3]'
    Wait-Diff 'other/new.txt'
    [PushSmokeInput]::Keys($taskMain,[int[]]@(37))
    Wait-Rejected { [int](Last-Selection).Groups[2].Value -eq 6 }
    Capture-Rejected '06-collapsed-folder.png' $taskMain
    [PushSmokeInput]::Key($taskMain,65,$false,$true)
    Wait-Selection 5 '[0, 1, 2, 3, 4]'
    if((Last-Selection).Groups[3].Value -ne '[0..6]'){throw 'Select All did not use one interval.'}
    Capture-Rejected '07-select-all-includes-hidden.png' $taskMain
    Swap-Selection $true
    Wait-Selection 5 '[0, 1, 2, 3, 4]'
    Wait-Diff 'group/old.txt' $true
    Capture-Rejected '08-swap-preserves-identities.png' $taskMain
    Click-Row 0
    Wait-Selection 4 '[0, 1, 2, 3]'
    [PushSmokeInput]::Keys($taskMain,[int[]]@(37))
    Wait-Rejected { [int](Last-Selection).Groups[2].Value -eq 2 }
    [PushSmokeInput]::AltKey($taskMain,37,$true)
    Wait-Diff 'group/c.txt' $true
    Wait-Selection 4 '[0, 1, 2, 3]'
    Capture-Rejected '09-multiple-file-navigation.png' $taskMain
    [PushSmokeInput]::AltKey($taskMain,39,$true)
    Wait-Diff 'group/old.txt' $true
    No-Patch { [PushSmokeInput]::AltKey($taskMain,39,$true) }
    No-Patch { Click-Row 0 $false $true; Wait-Selection 0 '[]' }
    Capture-Rejected '10-empty-selection-keeps-preview.png' $taskMain
    [PushSmokeInput]::AltKey($taskMain,39,$true)
    Wait-Diff 'z.txt' $true
    Wait-Selection 1 '[4]'
    [PushSmokeInput]::AltKey($taskMain,37,$true)
    Wait-Diff 'group/old.txt' $true
    Wait-Selection 1 '[3]'
    Capture-Rejected '11-single-file-navigation-expands.png' $taskMain
    [PushSmokeInput]::Key($taskMain,65,$false,$true)
    Wait-Selection 5 '[0, 1, 2, 3, 4]'
    $taskPrefs=(Get-ChildItem -LiteralPath (Join-Path $taskData 'projects') -Filter '*.comparison.json' -File | Select-Object -First 1).FullName
    $taskBackup=$taskPrefs+'.native-backup'
    Move-Item -LiteralPath $taskPrefs -Destination $taskBackup
    [IO.Directory]::CreateDirectory($taskPrefs) | Out-Null
    [PushSmokeInput]::Click($taskMain,120,155)
    Wait-Rejected { (Read-RejectedLog).Contains('Cannot save the comparison preferences:') -and (Last-Diff).Contains('swapped=true') }
    Wait-Selection 5 '[0, 1, 2, 3, 4]'
    Capture-Rejected '12-failed-swap-keeps-selection.png' $taskMain
    Remove-Item -LiteralPath $taskPrefs
    Move-Item -LiteralPath $taskBackup -Destination $taskPrefs
    [PushSmokeInput]::Click($taskMain,190,868)
    Wait-Rejected { (Read-RejectedLog).Contains('COMPARISON_SAVE error=false') -and (Last-Diff).Contains('error=false') }
    [PushSmokeInput]::Key($taskMain,68,$false,$true)
    Start-Sleep -Milliseconds 200
    [PushSmokeInput]::Key($taskMain,115,$false,$true)
    Wait-Rejected { (Read-RejectedLog).Contains('COMPARISON_EDITOR closed') }
    No-Patch { Click-Row 5; Wait-Selection 1 '[4]' }
    $beforeSave=Event-Count 'COMPARISON_SAVE error=false'
    No-Patch { [PushSmokeInput]::Click($taskMain,120,155); Wait-Rejected { (Event-Count 'COMPARISON_SAVE error=false') -gt $beforeSave } }
    Capture-Rejected '13-closed-preview-stays-closed.png' $taskMain
    [PushSmokeInput]::Keys($taskMain,[int[]]@(13))
    Wait-Diff 'z.txt'
    Capture-Rejected '14-explicit-preview-reopen.png' $taskMain
    if((Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $taskHead -or [Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index'))) -ne $taskIndex -or (Test-RejectedGit $taskRepo @('count-objects','-v')) -ne $taskObjects){throw 'Selection changed HEAD, the index, or Git objects.'}
    foreach($path in $taskWork.Keys){if([IO.File]::ReadAllText((Join-Path $taskRepo $path)) -ne $taskWork[$path]){throw "Selection changed the working file: $path"}}
    Start-Sleep -Milliseconds 700
    $idle=Read-RejectedLog
    Start-Sleep -Milliseconds 1600
    if((Read-RejectedLog) -ne $idle){throw 'The idle selection continued to read Git.'}
    $taskProcess.Refresh()
    [ordered]@{result='passed';fixture=$taskFixture;control_shift_selection=$true;keyboard_lead_and_toggle=$true;collapsed_folder_and_select_all=$true;compact_intervals=$true;swap_preserves_file_identities=$true;file_navigation_scope=$true;empty_selection_fallback=$true;failed_swap_keeps_selection=$true;closed_preview_kept_closed=$true;git_data_unchanged=$true;idle_refresh_loop=$false;working_set_mib=[math]::Round($taskProcess.WorkingSet64/1MB,2);private_memory_mib=[math]::Round($taskProcess.PrivateMemorySize64/1MB,2)} | ConvertTo-Json | Tee-Object -FilePath $taskResult
} catch {
    [ordered]@{result='failed';fixture=$taskFixture;error=$_.Exception.Message} | ConvertTo-Json | Set-Content -LiteralPath $taskResult
    throw
} finally {
    if($taskBackup -and (Test-Path -LiteralPath $taskBackup)){
        if(Test-Path -LiteralPath $taskPrefs){Remove-Item -LiteralPath $taskPrefs}
        Move-Item -LiteralPath $taskBackup -Destination $taskPrefs
    }
    Stop-Rejected
}
