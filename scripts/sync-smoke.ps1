$ErrorActionPreference = 'Stop'
$taskRoot = Split-Path -Parent $PSScriptRoot
$taskFixture = Join-Path $taskRoot ('.references\sync-smoke-' + [guid]::NewGuid().ToString('N'))
$taskArtifacts = Join-Path $taskRoot 'artifacts\sync-smoke'
[System.IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
$taskResult = Join-Path $taskArtifacts 'result.json'
[ordered]@{ result = 'running'; fixture = $taskFixture } | ConvertTo-Json | Set-Content -LiteralPath $taskResult
$taskRepo = & python (Join-Path $PSScriptRoot 'create-sync-fixture.py') $taskFixture
if ($LASTEXITCODE -ne 0) { throw 'Cannot create the isolated sync fixture.' }
$taskWriter = Join-Path $taskFixture 'writer'
$taskExpected = Get-Content -LiteralPath (Join-Path $taskFixture 'expected.json') -Raw | ConvertFrom-Json
. (Join-Path $PSScriptRoot 'native-input.ps1')

function Test-Git([string] $Repository, [string[]] $Arguments) {
    $output = & git -C $Repository @Arguments
    if ($LASTEXITCODE -ne 0) { throw "The fixture Git command failed: $Arguments" }
    return ($output -join "`n")
}
$taskLog = Join-Path $taskArtifacts 'events.log'
$taskInfo = [System.Diagnostics.ProcessStartInfo]::new()
$taskInfo.FileName = if ($env:RUSTGIT_NATIVE_TEST_EXECUTABLE) {
    $env:RUSTGIT_NATIVE_TEST_EXECUTABLE
} else {
    Join-Path $taskRoot 'target\release\ghostygit.exe'
}
$taskInfo.ArgumentList.Add($taskRepo)
$taskInfo.Environment['RUSTGIT_WATCH_DIAGNOSTICS'] = '1'
$taskInfo.Environment['RUSTGIT_DATA_DIR'] = $taskFixture + '-app-data'
$taskInfo.UseShellExecute = $false
$taskInfo.RedirectStandardError = $true
$taskProcess = [System.Diagnostics.Process]::Start($taskInfo)
$taskStream = [System.IO.FileStream]::new($taskLog,[System.IO.FileMode]::Create,[System.IO.FileAccess]::Write,[System.IO.FileShare]::ReadWrite,1,$true)
$taskCopy = $taskProcess.StandardError.BaseStream.CopyToAsync($taskStream)
function Read-SyncLog {
    $reader = [System.IO.StreamReader]::new([System.IO.File]::Open($taskLog,[System.IO.FileMode]::Open,[System.IO.FileAccess]::Read,[System.IO.FileShare]::ReadWrite))
    try { return $reader.ReadToEnd() } finally { $reader.Dispose() }
}
function Wait-Sync([scriptblock] $Condition) {
    for ($attempt = 0; $attempt -lt 120; $attempt++) {
        if ($taskProcess.HasExited) { throw 'The client exited during the sync test.' }
        if (& $Condition) { return }
        Start-Sleep -Milliseconds 100
    }
    throw ('The sync test did not reach its expected state: ' + $Condition.ToString() + '. Log: ' + (Read-SyncLog))
}
function Capture-Sync([string] $Name, [IntPtr] $Handle) {
    Start-Sleep -Milliseconds 250
    & (Join-Path $PSScriptRoot 'capture-window.ps1') -ProcessId $taskProcess.Id -WindowHandle $Handle.ToInt64() -OutputPath (Join-Path $taskArtifacts $Name)
}
function Open-Update {
    [PushSmokeInput]::Click($taskMain,600,134)
    [PushSmokeInput]::Key($taskMain,84,$false,$true)
    Wait-Sync { [PushSmokeInput]::Find($taskProcess.Id,'Update Project') -ne [IntPtr]::Zero }
    return [PushSmokeInput]::Find($taskProcess.Id,'Update Project')
}
function Find-MergeConfirmation { return [PushSmokeInput]::Find($taskProcess.Id,'Changes Excluded from Merge Commit') }
function Commit-Sync {
    [PushSmokeInput]::Click($taskMain,95,854)
    Wait-Sync { (Find-MergeConfirmation) -ne [IntPtr]::Zero }
    $script:taskConfirm = Find-MergeConfirmation
    Capture-Sync '05-excluded-files.png' $taskConfirm
}
try {
    Wait-Sync { (Read-SyncLog).Contains('STATE kind=Snapshot') }
    $taskMain = [PushSmokeInput]::FindMain($taskProcess.Id)
    Capture-Sync '00-ready.png' $taskMain
    $taskUpdate = Open-Update
    Capture-Sync '01-update.png' $taskUpdate
    [PushSmokeInput]::DirectKeys($taskUpdate,[int[]]@(13))
    Wait-Sync { (Test-Git $taskRepo @('rev-parse','HEAD')) -eq $taskExpected.fast_forward }
    Wait-Sync { (Read-SyncLog).Contains('STATE kind=Mutation') -and (Read-SyncLog).Contains("first_id=$($taskExpected.fast_forward)") }
    Capture-Sync '02-fast-forward.png' $taskMain

    [System.IO.File]::WriteAllText((Join-Path $taskWriter 'conflict.txt'),"remote`n")
    [System.IO.File]::WriteAllText((Join-Path $taskWriter 'other.txt'),"remote other`n")
    $null = Test-Git $taskWriter @('commit','-am','Remote conflicting change')
    $null = Test-Git $taskWriter @('push')
    [System.IO.File]::WriteAllText((Join-Path $taskRepo 'conflict.txt'),"local`n")
    $null = Test-Git $taskRepo @('commit','-am','Local conflicting change')
    $taskLocalHead = Test-Git $taskRepo @('rev-parse','HEAD')
    Wait-Sync { (Read-SyncLog).Contains("first_id=$taskLocalHead") }
    $taskUpdate = Open-Update
    [PushSmokeInput]::DirectKeys($taskUpdate,[int[]]@(13))
    Wait-Sync { (Read-SyncLog) -match 'FEEDBACK error=true message="[^\r\n]*CONFLICT' }
    Wait-Sync { (Read-SyncLog).Contains('changes=["conflict.txt", "other.txt"]') }
    [System.IO.File]::WriteAllText((Join-Path $taskRepo 'untracked.txt'),"status refresh`n")
    Wait-Sync { (Read-SyncLog) -match 'STATE kind=(Status|Snapshot)[^\r\n]*changes=\["conflict.txt", "other.txt", "untracked.txt"\]' }
    $taskFeedback = [regex]::Matches((Read-SyncLog),'FEEDBACK[^\r\n]*')
    if (-not $taskFeedback[$taskFeedback.Count - 1].Value.Contains('CONFLICT')) { throw 'Automatic status refresh erased the pull error.' }
    Capture-Sync '03-pull-conflict.png' $taskMain

    [PushSmokeInput]::Click($taskMain,84,134)
    [PushSmokeInput]::Click($taskMain,100,620)
    [PushSmokeInput]::Key($taskMain,75,$false,$true)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Type($taskMain,'Resolve merge')
    Capture-Sync '03-unresolved-attempt.png' $taskMain
    [PushSmokeInput]::Click($taskMain,95,854)
    Wait-Sync { (Read-SyncLog).Contains('Cannot commit changes due to unresolved conflicts.') }
    if ((Test-Git $taskRepo @('rev-parse','HEAD')) -ne $taskLocalHead) { throw 'The unresolved commit changed HEAD.' }

    $taskRefreshCount = [regex]::Matches((Read-SyncLog),'STATE kind=(Status|Snapshot)').Count
    [System.IO.File]::WriteAllText((Join-Path $taskRepo 'conflict.txt'),"resolved`n")
    $null = Test-Git $taskRepo @('add','conflict.txt')
    Wait-Sync { [regex]::Matches((Read-SyncLog),'STATE kind=(Status|Snapshot)').Count -gt $taskRefreshCount }
    Start-Sleep -Milliseconds 600
    [PushSmokeInput]::Click($taskMain,104,182)
    Wait-Sync { $records = [regex]::Matches((Read-SyncLog),'UI_CHANGE[^\r\n]*'); $records[$records.Count - 1].Value.Contains('checked=1 ') }
    Capture-Sync '04-selected-merge-file.png' $taskMain
    $taskIndex = [Convert]::ToBase64String([System.IO.File]::ReadAllBytes((Join-Path $taskRepo '.git\index')))
    Commit-Sync
    if ([PushSmokeInput]::IsWindowEnabled($taskMain)) { throw 'Merge confirmation did not disable its owner.' }
    if ([PushSmokeInput]::GetWindow($taskConfirm,4) -ne $taskMain) { throw 'Merge confirmation has the wrong native owner.' }
    [PushSmokeInput]::Key($taskConfirm,27)
    Wait-Sync { -not [PushSmokeInput]::IsWindow($taskConfirm) -and [PushSmokeInput]::IsWindowEnabled($taskMain) }
    if ((Test-Git $taskRepo @('rev-parse','HEAD')) -ne $taskLocalHead) { throw 'Cancel changed HEAD.' }
    if ([Convert]::ToBase64String([System.IO.File]::ReadAllBytes((Join-Path $taskRepo '.git\index'))) -ne $taskIndex) { throw 'Cancel changed the index.' }

    $taskHook = Join-Path $taskRepo '.git\hooks\pre-commit'
    [System.IO.File]::WriteAllText($taskHook,"#!/bin/sh`necho 'native merge hook rejection' >&2`nexit 1`n")
    $taskSaved = Test-Git $taskRepo @('ls-files','--stage','--','other.txt')
    Commit-Sync
    [PushSmokeInput]::Key($taskConfirm,13)
    Wait-Sync { (Read-SyncLog).Contains('native merge hook rejection') }
    Wait-Sync { [PushSmokeInput]::IsWindowEnabled($taskMain) }
    Capture-Sync '06-hook-rejected.png' $taskMain
    if ((Test-Git $taskRepo @('ls-files','--stage','--','other.txt')) -ne $taskSaved) { throw 'The rejected hook changed excluded staged content.' }
    if ((Test-Git $taskRepo @('rev-parse','HEAD')) -ne $taskLocalHead) { throw 'The rejected hook changed HEAD.' }
    Remove-Item -LiteralPath $taskHook
    Commit-Sync
    [PushSmokeInput]::Key($taskConfirm,13)
    Wait-Sync { (Test-Git $taskRepo @('rev-parse','HEAD')) -ne $taskLocalHead }
    $taskMergeHead = Test-Git $taskRepo @('rev-parse','HEAD')
    Wait-Sync { (Read-SyncLog).Contains("first_id=$taskMergeHead") }
    if ((Test-Git $taskRepo @('rev-list','--parents','-1','HEAD')).Split(' ').Count -ne 3) { throw 'The commit did not record both merge parents.' }
    if ((Test-Git $taskRepo @('show','HEAD:conflict.txt')) -ne 'resolved') { throw 'The merge committed the wrong resolution.' }
    if ((Test-Git $taskRepo @('show','-s','--format=%s','HEAD')) -ne 'Resolve merge') { throw 'The failed commit lost its message.' }
    if ((Test-Git $taskRepo @('show','HEAD:other.txt')) -ne 'base') { throw 'The merge included an excluded file.' }
    if ((Test-Git $taskRepo @('ls-files','--stage','--','other.txt')) -ne $taskSaved) { throw 'The merge lost excluded staged content.' }
    if (Test-Path -LiteralPath (Join-Path $taskRepo '.git\MERGE_HEAD')) { throw 'The merge remained active after commit.' }
    Capture-Sync '07-merge-completed.png' $taskMain
    [ordered]@{ result='passed'; fixture=$taskFixture; fast_forward=$true; pull_error_survives_refresh=$true; unresolved_commit_blocked=$true; cancel_preserves_index=$true; hook_failure_preserves_excluded_index=$true; retry_preserves_message=$true; merge_has_two_parents=$true; excluded_staged_content_preserved=$true } | ConvertTo-Json | Tee-Object -FilePath $taskResult
} catch {
    [ordered]@{ result='failed'; fixture=$taskFixture; error=$_.Exception.Message; stack=$_.ScriptStackTrace } | ConvertTo-Json | Set-Content -LiteralPath $taskResult
    throw
} finally {
    if (-not $taskProcess.HasExited) { [PushSmokeInput]::SendMessageW([PushSmokeInput]::FindMain($taskProcess.Id),0x10,[IntPtr]::Zero,[IntPtr]::Zero) | Out-Null }
    if (-not $taskProcess.WaitForExit(5000)) { $taskProcess.Kill(); $taskProcess.WaitForExit() }
    $null = $taskCopy.GetAwaiter().GetResult()
    $taskStream.Dispose()
}
