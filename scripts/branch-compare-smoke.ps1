param([int]$SwapX=120,[int]$SwapY=155)
$ErrorActionPreference='Stop'
$taskRoot=Split-Path -Parent $PSScriptRoot
$taskFixture=Join-Path $taskRoot ('.references\branch-compare-' + [guid]::NewGuid().ToString('N'))
$taskArtifacts=Join-Path $taskRoot 'artifacts\branch-compare-smoke'
[IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
$taskResult=Join-Path $taskArtifacts 'result.json'
if(Test-Path -LiteralPath $taskResult){Remove-Item -LiteralPath $taskResult}
$taskMenu=(& python (Join-Path $PSScriptRoot 'create-menu-fixture.py') $taskFixture --all-refs) | ConvertFrom-Json
if($LASTEXITCODE -ne 0){throw 'Cannot create the isolated comparison fixture.'}
$taskRepo=$taskMenu.repo
$taskData=$taskMenu.data
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')
[IO.Directory]::CreateDirectory((Join-Path $taskRepo 'rename')) | Out-Null
[IO.File]::WriteAllText((Join-Path $taskRepo 'compare.txt'),"base text`n")
[IO.File]::WriteAllText((Join-Path $taskRepo 'rename/old.txt'),("rename content`n"*12))
$null=Test-RejectedGit $taskRepo @('add','--','compare.txt','rename/old.txt')
$null=Test-RejectedGit $taskRepo @('commit','-m','Comparison base')
$null=Test-RejectedGit $taskRepo @('switch','-c','compare-feature')
[IO.File]::WriteAllText((Join-Path $taskRepo 'compare.txt'),"reference text`n")
$null=Test-RejectedGit $taskRepo @('mv','rename/old.txt','rename/new.txt')
$null=Test-RejectedGit $taskRepo @('add','--','compare.txt')
$null=Test-RejectedGit $taskRepo @('commit','-m','Comparison source')
$taskSource=Test-RejectedGit $taskRepo @('rev-parse','HEAD')
$null=Test-RejectedGit $taskRepo @('switch','main')
$null=Test-RejectedGit $taskRepo @('update-ref','refs/remotes/origin/compare-feature',$taskSource)
$null=Test-RejectedGit $taskRepo @('tag','compare-tag',$taskSource)
[IO.File]::WriteAllText((Join-Path $taskRepo 'compare.txt'),"staged text`n")
$null=Test-RejectedGit $taskRepo @('add','--','compare.txt')
[IO.File]::WriteAllText((Join-Path $taskRepo 'compare.txt'),"working text`n")
[IO.File]::WriteAllText((Join-Path $taskRepo 'untracked.txt'),"untracked data`n")
$taskHead=Test-RejectedGit $taskRepo @('rev-parse','HEAD')
$taskIndex=[Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index')))
$taskObjects=Test-RejectedGit $taskRepo @('count-objects','-v')
$taskDirty=[IO.File]::ReadAllText((Join-Path $taskRepo 'src/main.rs'))
function Comparison-Feedback {
    $events=[regex]::Matches((Read-RejectedLog),'COMPARISON_DIFF swapped=(true|false) path=(Some\("([^"\r\n]*)"\)|None) error=(true|false) status="([^\r\n]*)')
    if($events.Count -eq 0){return $null}
    return $events[-1]
}
function Wait-ComparisonDiff([bool]$Swapped,[string]$Path='') {
    Wait-Rejected {
        $event=Comparison-Feedback
        $event -and $event.Groups[1].Value -eq $Swapped.ToString().ToLowerInvariant() -and $event.Groups[4].Value -eq 'false' -and $event.Groups[5].Value -match '^\d+ differences' -and ($Path -eq '' -or $event.Groups[3].Value.Replace('\\','/').EndsWith($Path))
    }
}
function Open-Comparison([string]$Name,[bool]$ExpectError=$false) {
    $before=[regex]::Matches((Read-RejectedLog),'COMPARISON source=').Count
    $beforeDiff=[regex]::Matches((Read-RejectedLog),'COMPARISON_DIFF ').Count
    [PushSmokeInput]::Click($taskMain,355,20)
    Start-Sleep -Milliseconds 200
    [PushSmokeInput]::Key($taskMain,65,$false,$true)
    [PushSmokeInput]::Type($taskMain,$Name)
    Start-Sleep -Milliseconds 200
    [PushSmokeInput]::DirectKeys($taskMain,[int[]]@(36,13))
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::DirectKeys($taskMain,[int[]]@(36,40,40,13))
    if($ExpectError){Wait-Rejected { [regex]::Matches((Read-RejectedLog),'COMPARISON_DIFF ').Count -gt $beforeDiff -and (Comparison-Feedback).Groups[4].Value -eq 'true' };return}
    Wait-Rejected { [regex]::Matches((Read-RejectedLog),'COMPARISON source=').Count -gt $before }
    $plans=[regex]::Matches((Read-RejectedLog),'COMPARISON source=[^\r\n]*')
    if(-not $plans[-1].Value.EndsWith('files=[]')){Wait-Rejected { [regex]::Matches((Read-RejectedLog),'COMPARISON_DIFF ').Count -gt $beforeDiff }}
    if(-not [PushSmokeInput]::IsWindowEnabled($taskMain)){throw 'The comparison disabled the main window.'}
    Start-Sleep -Milliseconds 200
}
function Preference-File {
    return (Get-ChildItem -LiteralPath (Join-Path $taskData 'projects') -Filter '*.comparison.json' -File -ErrorAction SilentlyContinue | Select-Object -First 1).FullName
}
function Preference-Swapped {
    $path=Preference-File
    if(-not $path){return $null}
    $stream=[IO.File]::Open($path,[IO.FileMode]::Open,[IO.FileAccess]::Read,([IO.FileShare]::ReadWrite -bor [IO.FileShare]::Delete))
    $reader=[IO.StreamReader]::new($stream)
    try { return ($reader.ReadToEnd() | ConvertFrom-Json)[1].swapped } finally { $reader.Dispose() }
}
function Swap-Comparison([bool]$Swapped) {
    $before=[regex]::Matches((Read-RejectedLog),'COMPARISON_DIFF ').Count
    [PushSmokeInput]::Click($taskMain,$SwapX,$SwapY)
    Wait-Rejected { (Preference-Swapped) -eq $Swapped }
    Wait-Rejected { [regex]::Matches((Read-RejectedLog),'COMPARISON_DIFF ').Count -gt $before }
    Wait-ComparisonDiff $Swapped
}
function Close-Comparison {
    $before=[regex]::Matches((Read-RejectedLog),'COMPARISON_EDITOR closed').Count
    Start-Sleep -Milliseconds 200
    [PushSmokeInput]::Key($taskMain,68,$false,$true)
    Start-Sleep -Milliseconds 200
    [PushSmokeInput]::Key($taskMain,115,$false,$true)
    Wait-Rejected { [regex]::Matches((Read-RejectedLog),'COMPARISON_EDITOR closed').Count -gt $before }
    Start-Sleep -Milliseconds 250
    if($taskProcess.HasExited){throw 'Closing the comparison exited the application.'}
}
function Close-Changes([bool]$Mouse=$false) {
    $before=[regex]::Matches((Read-RejectedLog),'COMPARISON_CLOSED').Count
    Start-Sleep -Milliseconds 200
    if($Mouse){[PushSmokeInput]::Click($taskMain,318,65)}else{[PushSmokeInput]::Key($taskMain,115,$false,$true)}
    Wait-Rejected { [regex]::Matches((Read-RejectedLog),'COMPARISON_CLOSED').Count -gt $before }
}
function Check-ComparisonData {
    if((Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $taskHead -or [Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index'))) -ne $taskIndex -or (Test-RejectedGit $taskRepo @('count-objects','-v')) -ne $taskObjects){throw 'Comparison changed HEAD, the index, or the object database.'}
    if([IO.File]::ReadAllText((Join-Path $taskRepo 'compare.txt')) -ne "working text`n" -or [IO.File]::ReadAllText((Join-Path $taskRepo 'src/main.rs')) -ne $taskDirty -or [IO.File]::ReadAllText((Join-Path $taskRepo 'untracked.txt')) -ne "untracked data`n"){throw 'Comparison changed working files.'}
}
try {
    Start-Rejected 'comparison-initial'
    [PushSmokeInput]::Click($taskMain,20,105)
    Wait-Rejected { (Read-RejectedLog).Contains('PROJECT directory=') }
    Capture-Rejected '00-project-before-comparison.png' $taskMain
    Open-Comparison 'compare-feature'
    Wait-ComparisonDiff $false 'rename/new.txt'
    Capture-Rejected '01-working-left-renamed-file.png' $taskMain
    [PushSmokeInput]::Keys($taskMain,[int[]]@(35))
    Wait-ComparisonDiff $false 'compare.txt'
    Capture-Rejected '02-working-and-reference-text.png' $taskMain
    Swap-Comparison $true
    Capture-Rejected '03-swapped-reference-left.png' $taskMain
    [PushSmokeInput]::Key($taskMain,68,$false,$true)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Keys($taskMain,[int[]]@(118,27))
    Start-Sleep -Milliseconds 200
    [PushSmokeInput]::Keys($taskMain,[int[]]@(36,39))
    Wait-ComparisonDiff $true 'rename/old.txt'
    Capture-Rejected '04-swapped-rename-selection.png' $taskMain
    [PushSmokeInput]::Click($taskMain,20,105)
    Capture-Rejected '04b-project-restored.png' $taskMain
    [PushSmokeInput]::Click($taskMain,20,145)
    Start-Sleep -Milliseconds 200
    [PushSmokeInput]::Keys($taskMain,[int[]]@(35))
    Wait-ComparisonDiff $true 'compare.txt'
    [PushSmokeInput]::Click($taskMain,20,145)
    Capture-Rejected '04c-hidden-changes-keeps-preview.png' $taskMain
    [PushSmokeInput]::Keys($taskMain,[int[]]@(27))
    Start-Sleep -Milliseconds 200
    Capture-Rejected '04d-escape-restores-changes.png' $taskMain
    [PushSmokeInput]::Click($taskMain,420,65)
    Capture-Rejected '05-log-tab-keeps-comparison.png' $taskMain
    [PushSmokeInput]::Click($taskMain,540,65)
    Capture-Rejected '05b-return-to-diff.png' $taskMain
    Close-Comparison
    Capture-Rejected '05a-preview-closed-file-list-kept.png' $taskMain
    $beforePreview=[regex]::Matches((Read-RejectedLog),'COMPARISON_DIFF ').Count
    [PushSmokeInput]::Keys($taskMain,[int[]]@(35,13))
    Wait-Rejected { [regex]::Matches((Read-RejectedLog),'COMPARISON_DIFF ').Count -gt $beforePreview }
    Wait-ComparisonDiff $true 'compare.txt'
    Close-Comparison
    Open-Comparison 'origin/compare-feature'
    Wait-ComparisonDiff $true
    Capture-Rejected '06-remote-reference.png' $taskMain
    Close-Comparison
    Open-Comparison 'compare-tag'
    Wait-ComparisonDiff $true
    Capture-Rejected '07-tag-reference.png' $taskMain
    Swap-Comparison $false
    Close-Comparison
    Check-ComparisonData
    Stop-Rejected
    Start-Rejected 'comparison-restarted'
    Open-Comparison 'compare-feature'
    Wait-ComparisonDiff $false
    Capture-Rejected '08-swap-choice-after-restart.png' $taskMain
    $taskPrefs=Preference-File
    $taskBackup=$taskPrefs+'.native-backup'
    Move-Item -LiteralPath $taskPrefs -Destination $taskBackup
    [IO.Directory]::CreateDirectory($taskPrefs) | Out-Null
    [PushSmokeInput]::Click($taskMain,$SwapX,$SwapY)
    Wait-Rejected { (Read-RejectedLog).Contains('Cannot save the comparison preferences:') }
    Start-Sleep -Milliseconds 350
    Capture-Rejected '09-preference-save-error.png' $taskMain
    $beforeRetry=[regex]::Matches((Read-RejectedLog),'COMPARISON_SAVE error=true').Count
    [PushSmokeInput]::Click($taskMain,190,868)
    Wait-Rejected { [regex]::Matches((Read-RejectedLog),'COMPARISON_SAVE error=true').Count -gt $beforeRetry }
    Capture-Rejected '09b-blocked-retry-keeps-error.png' $taskMain
    Remove-Item -LiteralPath $taskPrefs
    Move-Item -LiteralPath $taskBackup -Destination $taskPrefs
    $beforeRetry=[regex]::Matches((Read-RejectedLog),'COMPARISON_SAVE error=false').Count
    [PushSmokeInput]::Click($taskMain,190,868)
    Wait-Rejected { [regex]::Matches((Read-RejectedLog),'COMPARISON_SAVE error=false').Count -gt $beforeRetry }
    Wait-ComparisonDiff $false
    Swap-Comparison $true
    Capture-Rejected '10-preference-save-retry.png' $taskMain
    Check-ComparisonData
    Close-Comparison
    $null=Test-RejectedGit $taskRepo @('restore','--source=HEAD','--staged','--worktree','--','compare.txt','src/main.rs')
    $taskCleanIndex=[Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index')))
    Start-Sleep -Milliseconds 700
    Open-Comparison 'main'
    Wait-Rejected { (Read-RejectedLog) -match 'COMPARISON source="refs/heads/main"[^\r\n]*files=\[\]' }
    Capture-Rejected '11-no-differences.png' $taskMain
    if([Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index'))) -ne $taskCleanIndex -or (Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $taskHead){throw 'An empty comparison changed the repository.'}
    [PushSmokeInput]::Key($taskMain,68,$false,$true)
    Close-Changes
    $taskPrefs=Preference-File
    Move-Item -LiteralPath $taskPrefs -Destination $taskBackup
    [IO.File]::WriteAllText($taskPrefs,'invalid')
    Open-Comparison 'main' $true
    Capture-Rejected '13-load-error-without-false-empty-state.png' $taskMain
    Remove-Item -LiteralPath $taskPrefs
    Move-Item -LiteralPath $taskBackup -Destination $taskPrefs
    Close-Changes $true
    Capture-Rejected '12-changes-closed.png' $taskMain
    Start-Sleep -Seconds 5
    $taskProcess.Refresh()
    [ordered]@{result='passed';fixture=$taskFixture;left_changes_tool_window=$true;nonmodal_tab=$true;working_left_by_default=$true;renamed_paths_in_both_directions=$true;keyboard_file_navigation=$true;project_panel_return=$true;preview_close_keeps_file_list=$true;log_tab_retains_comparison=$true;remote_and_tag_sources=$true;swap_choice_survives_restart=$true;preference_failure_and_retry=$true;head_index_objects_and_work_preserved=$true;empty_comparison=$true;preference_load_error=$true;working_set_mib=[Math]::Round($taskProcess.WorkingSet64/1MB,2);private_mib=[Math]::Round($taskProcess.PrivateMemorySize64/1MB,2)} | ConvertTo-Json | Set-Content -LiteralPath $taskResult
    Get-Content -LiteralPath $taskResult
} finally {
    if($taskBackup -and (Test-Path -LiteralPath $taskBackup)) {
        if(Test-Path -LiteralPath $taskPrefs){Remove-Item -LiteralPath $taskPrefs}
        Move-Item -LiteralPath $taskBackup -Destination $taskPrefs
    }
    Stop-Rejected
}
