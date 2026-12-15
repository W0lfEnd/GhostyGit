param([string] $Executable = 'target\release\ghostygit.exe')

$ErrorActionPreference = 'Stop'
$taskRoot = Split-Path -Parent $PSScriptRoot
$taskFixture = Join-Path $taskRoot ('.references\ui-smoke-' + [guid]::NewGuid().ToString('N'))
$taskArtifacts = Join-Path $taskRoot 'artifacts\ui-smoke'
[System.IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
[ordered]@{ result = 'running'; fixture = $taskFixture } | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $taskArtifacts 'result.json')
& python (Join-Path $PSScriptRoot 'create-fixture.py') $taskFixture
if ($LASTEXITCODE -ne 0) { throw 'Cannot create the isolated UI fixture.' }

. (Join-Path $PSScriptRoot 'native-input.ps1')

$taskInfo = New-Object System.Diagnostics.ProcessStartInfo
$taskInfo.FileName = [System.IO.Path]::GetFullPath((Join-Path $taskRoot $Executable))
$taskInfo.ArgumentList.Add($taskFixture)
$taskInfo.Environment['RUSTGIT_DATA_DIR'] = $taskFixture + '-app-data'
$taskInfo.UseShellExecute = $false
$taskProcess = [System.Diagnostics.Process]::Start($taskInfo)
try {
    for ($taskAttempt = 0; $taskAttempt -lt 100; $taskAttempt++) {
        $taskProcess.Refresh()
        if ($taskProcess.HasExited) { throw 'The Git client exited before the smoke test.' }
        if ($taskProcess.MainWindowHandle -ne [IntPtr]::Zero) { break }
        Start-Sleep -Milliseconds 100
    }
    $taskHandle = $taskProcess.MainWindowHandle
    if ($taskHandle -eq [IntPtr]::Zero) { throw 'The Git client did not open a window.' }
    Start-Sleep -Milliseconds 1200
    & (Join-Path $PSScriptRoot 'capture-window.ps1') -ProcessId $taskProcess.Id -OutputPath (Join-Path $taskArtifacts '01-main.png')
    [PushSmokeInput]::Click($taskHandle, 170, 186)
    [PushSmokeInput]::Key($taskHandle, 13)
    Start-Sleep -Milliseconds 400
    & (Join-Path $PSScriptRoot 'capture-window.ps1') -ProcessId $taskProcess.Id -OutputPath (Join-Path $taskArtifacts '02-working-diff.png')
    [PushSmokeInput]::Click($taskHandle, 100, 620)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Type($taskHandle, 'UI smoke: commit selected changes')
    [PushSmokeInput]::Key($taskHandle, 13)
    [PushSmokeInput]::Key($taskHandle, 13)
    [PushSmokeInput]::Type($taskHandle, 'Перевірка тексту: зміни 🚀')
    Start-Sleep -Milliseconds 300
    & (Join-Path $PSScriptRoot 'capture-window.ps1') -ProcessId $taskProcess.Id -OutputPath (Join-Path $taskArtifacts '03-message.png')
    [PushSmokeInput]::Click($taskHandle, 90, 864)
    $taskSubject = ''
    for ($taskAttempt = 0; $taskAttempt -lt 50; $taskAttempt++) {
        $taskSubject = & git -C $taskFixture log -1 --format=%s
        if ($taskSubject -eq 'UI smoke: commit selected changes') { break }
        Start-Sleep -Milliseconds 100
    }
    if ($taskSubject -ne 'UI smoke: commit selected changes') { throw 'The commit button did not create the expected commit.' }
    $taskBody = (& git -C $taskFixture log -1 --format=%B) -join "`n"
    if (-not $taskBody.Contains('Перевірка тексту: зміни 🚀')) { throw 'The editor did not preserve multiline Unicode text.' }
    $taskStatus = & git -C $taskFixture status --porcelain
    if ($taskStatus | Where-Object { $_ -notmatch '^\?\?' }) { throw 'The UI commit left tracked changes in the fixture.' }
    if (@($taskStatus).Count -ne 2) { throw 'The UI commit changed the unselected untracked files.' }
    Start-Sleep -Milliseconds 300
    & (Join-Path $PSScriptRoot 'capture-window.ps1') -ProcessId $taskProcess.Id -OutputPath (Join-Path $taskArtifacts '04-committed.png')
    $taskProcess.Refresh()
    [ordered]@{
        result = 'passed'
        fixture = $taskFixture
        commit = (& git -C $taskFixture rev-parse HEAD)
        working_set_mib = [math]::Round($taskProcess.WorkingSet64 / 1MB, 2)
        private_memory_mib = [math]::Round($taskProcess.PrivateMemorySize64 / 1MB, 2)
        executable_bytes = (Get-Item -LiteralPath $taskInfo.FileName).Length
    } | ConvertTo-Json | Tee-Object -FilePath (Join-Path $taskArtifacts 'result.json')
} catch {
    [ordered]@{ result = 'failed'; fixture = $taskFixture; error = $_.Exception.Message } | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $taskArtifacts 'result.json')
    throw
} finally {
    $taskProcess.Refresh()
    if (-not $taskProcess.HasExited) { [void]$taskProcess.CloseMainWindow() }
}
