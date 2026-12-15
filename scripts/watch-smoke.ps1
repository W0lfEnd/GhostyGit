$ErrorActionPreference = 'Stop'
$taskRoot = Split-Path -Parent $PSScriptRoot
$taskFixture = Join-Path $taskRoot ('.references\watch-smoke-' + [guid]::NewGuid().ToString('N'))
$taskArtifacts = Join-Path $taskRoot 'artifacts\watch-smoke'
[System.IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
$taskResultPath = Join-Path $taskArtifacts 'result.json'
[ordered]@{ result = 'running'; fixture = $taskFixture } | ConvertTo-Json | Set-Content -LiteralPath $taskResultPath
& python (Join-Path $PSScriptRoot 'create-fixture.py') $taskFixture
if ($LASTEXITCODE -ne 0) { throw 'Cannot create the isolated watcher fixture.' }
$taskHead = & git -C $taskFixture rev-parse HEAD

. (Join-Path $PSScriptRoot 'native-input.ps1')

$taskLog = Join-Path $taskArtifacts 'events.log'
$taskInfo = New-Object System.Diagnostics.ProcessStartInfo
$taskInfo.FileName = Join-Path $taskRoot 'target\release\ghostygit.exe'
$taskInfo.ArgumentList.Add($taskFixture)
$taskInfo.Environment['RUSTGIT_WATCH_DIAGNOSTICS'] = '1'
$taskInfo.Environment['RUSTGIT_DATA_DIR'] = $taskFixture + '-app-data'
$taskInfo.UseShellExecute = $false
$taskInfo.RedirectStandardError = $true
$taskProcess = [System.Diagnostics.Process]::Start($taskInfo)
$taskLogStream = [System.IO.FileStream]::new($taskLog, [System.IO.FileMode]::Create, [System.IO.FileAccess]::Write, [System.IO.FileShare]::ReadWrite, 1, $true)
$taskCopy = $taskProcess.StandardError.BaseStream.CopyToAsync($taskLogStream)

function Read-WatchLog {
    $taskReader = [System.IO.StreamReader]::new([System.IO.File]::Open($taskLog, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::ReadWrite))
    try { return $taskReader.ReadToEnd() } finally { $taskReader.Dispose() }
}

function Wait-WatchLog([scriptblock] $Condition) {
    for ($taskAttempt = 0; $taskAttempt -lt 100; $taskAttempt++) {
        $taskProcess.Refresh()
        if ($taskProcess.HasExited) { throw 'The Git client exited during the watcher test.' }
        $taskContent = Read-WatchLog
        if (& $Condition $taskContent) { return $taskContent }
        Start-Sleep -Milliseconds 100
    }
    throw ('Automatic refresh did not reach the expected state. Condition: ' + $Condition.ToString() + '. Log: ' + $taskContent)
}

try {
    $null = Wait-WatchLog { param($log) $log.Contains('STATE kind=Snapshot') }
    $taskHandle = $taskProcess.MainWindowHandle
    [PushSmokeInput]::Click($taskHandle,600,134)
    $null = Wait-WatchLog { param($log) $log.Contains('selected_id=' + $taskHead) }
    $taskBaseline = Read-WatchLog
    $taskBaselineSnapshots = [regex]::Matches($taskBaseline, 'STATE kind=Snapshot').Count

    # No focus changes or refresh clicks occur between these external writes.
    [System.IO.File]::WriteAllText((Join-Path $taskFixture 'external.txt'), "External file created.`n")
    $null = Wait-WatchLog { param($log) $log.Contains('STATE kind=Status') -and $log.Contains('external.txt') }
    & (Join-Path $PSScriptRoot 'capture-window.ps1') -ProcessId $taskProcess.Id -OutputPath (Join-Path $taskArtifacts '01-created.png')
    [System.IO.File]::Delete((Join-Path $taskFixture 'external.txt'))
    $null = Wait-WatchLog { param($log)
        $records = [regex]::Matches($log, 'STATE kind=Status[^\r\n]*')
        $records.Count -gt 1 -and -not $records[$records.Count-1].Value.Contains('external.txt')
    }

    & (Join-Path $PSScriptRoot 'capture-window.ps1') -ProcessId $taskProcess.Id -OutputPath (Join-Path $taskArtifacts '01-removed.png')
    [PushSmokeInput]::Click($taskHandle,170,186)
    Start-Sleep -Milliseconds 60
    [PushSmokeInput]::Click($taskHandle,170,186)
    $null = Wait-WatchLog { param($log) $log.Contains('PREVIEW patch=') }
    [System.IO.File]::WriteAllText((Join-Path $taskFixture 'README.md'), "# External update marker`n`nA longer changed preview.`n")
    $taskUpdated = Wait-WatchLog { param($log) $log.Contains('PREVIEW patch=') -and $log.Contains('+# External update marker') }
    if ([regex]::Matches($taskUpdated, 'STATE kind=Snapshot').Count -ne $taskBaselineSnapshots) {
        throw 'A working file change reset the history session.'
    }
    $taskLastState = [regex]::Matches($taskUpdated, 'STATE [^\r\n]*') | Select-Object -Last 1
    if (-not $taskLastState.Value.Contains('selected_id=' + $taskHead)) { throw 'A working file change lost the selected commit.' }
    & (Join-Path $PSScriptRoot 'capture-window.ps1') -ProcessId $taskProcess.Id -OutputPath (Join-Path $taskArtifacts '02-updated-diff.png')

    & git -C $taskFixture add README.md
    if ($LASTEXITCODE -ne 0) { throw 'Cannot stage the external test change.' }
    & git -C $taskFixture commit -m 'External watcher commit'
    if ($LASTEXITCODE -ne 0) { throw 'Cannot create the external test commit.' }
    $taskExternalHead = & git -C $taskFixture rev-parse HEAD
    $null = Wait-WatchLog { param($log) $log.Contains('first_id=' + $taskExternalHead) }
    & git -C $taskFixture switch -c watcher-branch
    if ($LASTEXITCODE -ne 0) { throw 'Cannot create the isolated test branch.' }
    $null = Wait-WatchLog { param($log) $log.Contains('branch="watcher-branch"') }
    & (Join-Path $PSScriptRoot 'capture-window.ps1') -ProcessId $taskProcess.Id -OutputPath (Join-Path $taskArtifacts '03-external-commit.png')

    # An idle repository must not trigger a cycle of Git reads and filesystem events.
    Start-Sleep -Milliseconds 700
    $taskIdle = Read-WatchLog
    Start-Sleep -Milliseconds 1600
    $taskAfterIdle = Read-WatchLog
    if ($taskAfterIdle -ne $taskIdle) { throw 'The idle watcher continued to refresh the repository.' }
    $taskProcess.Refresh()
    [ordered]@{
        result = 'passed'
        fixture = $taskFixture
        created_and_removed_file = $true
        open_diff_updated = $true
        working_changes_preserved_history = $true
        external_commit = $taskExternalHead
        external_branch = 'watcher-branch'
        idle_refresh_loop = $false
        working_set_mib = [math]::Round($taskProcess.WorkingSet64 / 1MB,2)
        private_memory_mib = [math]::Round($taskProcess.PrivateMemorySize64 / 1MB,2)
    } | ConvertTo-Json | Tee-Object -FilePath $taskResultPath
} catch {
    [ordered]@{ result = 'failed'; fixture = $taskFixture; error = $_.Exception.Message } | ConvertTo-Json | Set-Content -LiteralPath $taskResultPath
    throw
} finally {
    $taskProcess.Refresh()
    if (-not $taskProcess.HasExited) { [void]$taskProcess.CloseMainWindow() }
    if ($taskProcess.WaitForExit(5000)) { $null = $taskCopy.GetAwaiter().GetResult(); $taskLogStream.Dispose() }
}
