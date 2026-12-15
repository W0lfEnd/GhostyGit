param(
    [ValidatePattern('^[a-z0-9-]+$')] [string] $ArtifactsName = 'push-smoke',
    [switch] $DisableDirectComposition
)
$ErrorActionPreference = 'Stop'
$taskRoot = Split-Path -Parent $PSScriptRoot
$taskFixture = Join-Path $taskRoot ('.references\push-smoke-' + [guid]::NewGuid().ToString('N'))
$taskArtifacts = Join-Path (Join-Path $taskRoot 'artifacts') $ArtifactsName
[System.IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
$taskRepo = & python (Join-Path $PSScriptRoot 'create-push-fixture.py') $taskFixture
if ($LASTEXITCODE -ne 0) { throw 'Cannot create the isolated push fixture.' }
$taskRemote = Join-Path $taskFixture 'remote.git'
$taskResult = Join-Path $taskArtifacts 'result.json'
[ordered]@{ result = 'running'; fixture = $taskFixture } | ConvertTo-Json | Set-Content -LiteralPath $taskResult

. (Join-Path $PSScriptRoot 'native-input.ps1')

$taskLog = Join-Path $taskArtifacts 'events.log'
$taskInfo = New-Object System.Diagnostics.ProcessStartInfo
$taskInfo.FileName = Join-Path $taskRoot 'target\release\ghostygit.exe'
$taskInfo.ArgumentList.Add($taskRepo)
$taskInfo.Environment['RUSTGIT_WATCH_DIAGNOSTICS'] = '1'
$taskInfo.Environment['RUSTGIT_PUSH_DIAGNOSTICS'] = '1'
if ($DisableDirectComposition) { $taskInfo.Environment['GPUI_DISABLE_DIRECT_COMPOSITION'] = '1' }
$taskInfo.Environment['RUSTGIT_DATA_DIR'] = $taskFixture + '-app-data'
$taskInfo.UseShellExecute = $false
$taskInfo.RedirectStandardError = $true
$taskProcess = [System.Diagnostics.Process]::Start($taskInfo)
$taskLogStream = [System.IO.FileStream]::new($taskLog,[System.IO.FileMode]::Create,[System.IO.FileAccess]::Write,[System.IO.FileShare]::ReadWrite,1,$true)
$taskCopy = $taskProcess.StandardError.BaseStream.CopyToAsync($taskLogStream)
$taskMemory = [System.Collections.Generic.List[object]]::new()

function Read-PushLog {
    $reader = [System.IO.StreamReader]::new([System.IO.File]::Open($taskLog,[System.IO.FileMode]::Open,[System.IO.FileAccess]::Read,[System.IO.FileShare]::ReadWrite))
    try { return $reader.ReadToEnd() } finally { $reader.Dispose() }
}
function Wait-PushCondition([scriptblock] $Condition) {
    for ($attempt = 0; $attempt -lt 100; $attempt++) {
        $taskProcess.Refresh()
        if ($taskProcess.HasExited) { throw 'The client exited during the push test.' }
        if (& $Condition) { return }
        Start-Sleep -Milliseconds 100
    }
    throw ('The push test did not reach its expected state. Condition: ' + $Condition.ToString() + '. Log: ' + (Read-PushLog))
}
function Find-PushDialog { return [PushSmokeInput]::Find($taskProcess.Id,'Push Commits to push-fixture') }
function Capture-Push([string] $Name,[IntPtr] $Handle) {
    Start-Sleep -Milliseconds 250
    & (Join-Path $PSScriptRoot 'capture-window.ps1') -ProcessId $taskProcess.Id -WindowHandle $Handle.ToInt64() -OutputPath (Join-Path $taskArtifacts $Name)
}
function Record-PushMemory([string] $Stage) {
    $taskProcess.Refresh()
    $taskMemory.Add([ordered]@{ stage = $Stage; private_memory_mib = [math]::Round($taskProcess.PrivateMemorySize64 / 1MB,2); working_set_mib = [math]::Round($taskProcess.WorkingSet64 / 1MB,2) })
}

try {
    Wait-PushCondition { (Read-PushLog).Contains('STATE kind=Snapshot') }
    $taskMain = [PushSmokeInput]::FindMain($taskProcess.Id)
    $taskSnapshotsBeforeCancel = [regex]::Matches((Read-PushLog),'STATE kind=Snapshot').Count
    [PushSmokeInput]::Key($taskMain,75,$true,$true)
    Wait-PushCondition { (Find-PushDialog) -ne [IntPtr]::Zero -and (Read-PushLog).Contains('PUSH kind=PushSelection loaded=2') }
    $taskDialog = Find-PushDialog
    if ([PushSmokeInput]::IsWindowEnabled($taskMain)) { throw 'The Push dialog did not disable its owner.' }
    if ([PushSmokeInput]::GetWindow($taskDialog,4) -ne $taskMain) { throw 'The Push dialog has the wrong native owner.' }
    Capture-Push '01-outgoing.png' $taskDialog
    Record-PushMemory 'first-open'
    [PushSmokeInput]::Click($taskDialog,150,78)
    Wait-PushCondition { (Read-PushLog).Contains('PUSH kind=PushSelection loaded=2 selected=1 files=["README.md"]') }
    Capture-Push '02-selected-commit.png' $taskDialog
    [PushSmokeInput]::Click($taskDialog,749,517)
    Wait-PushCondition { -not [PushSmokeInput]::IsWindow($taskDialog) -and [PushSmokeInput]::IsWindowEnabled($taskMain) }
    Record-PushMemory 'first-close'
    Start-Sleep -Milliseconds 400
    $taskSnapshotsAfterCancel = [regex]::Matches((Read-PushLog),'STATE kind=Snapshot').Count
    if ($taskSnapshotsAfterCancel -ne $taskSnapshotsBeforeCancel) { throw 'Closing an unchanged Push dialog reloaded the main history.' }

    [PushSmokeInput]::Key($taskMain,75,$true,$true)
    Wait-PushCondition { (Find-PushDialog) -ne [IntPtr]::Zero }
    $taskDialog = Find-PushDialog
    Start-Sleep -Milliseconds 600
    [PushSmokeInput]::Click($taskDialog,685,517)
    Start-Sleep -Milliseconds 150
    if (-not [PushSmokeInput]::IsWindow($taskDialog)) { throw 'The Push options arrow executed a push.' }
    Capture-Push '03-push-options.png' $taskDialog
    $taskMenu = [PushSmokeInput]::Find($taskProcess.Id,'Push options')
    if ($taskMenu -eq [IntPtr]::Zero) { throw 'The Push options popup did not open.' }
    if (-not [PushSmokeInput]::IsWindowEnabled($taskDialog)) { throw 'The Push options popup disabled its parent.' }
    Capture-Push '03-force-options.png' $taskMenu
    [PushSmokeInput]::Key($taskMenu,27)
    Wait-PushCondition { -not [PushSmokeInput]::IsWindow($taskMenu) }
    Start-Sleep -Milliseconds 150
    if (-not [PushSmokeInput]::IsWindow($taskDialog)) { throw 'Escape closed the dialog before its options menu.' }
    [PushSmokeInput]::Key($taskDialog,27)
    Wait-PushCondition { -not [PushSmokeInput]::IsWindow($taskDialog) }

    [PushSmokeInput]::Key($taskMain,75,$true,$true)
    Wait-PushCondition { (Find-PushDialog) -ne [IntPtr]::Zero }
    $taskDialog = Find-PushDialog
    Start-Sleep -Milliseconds 600
    $taskHead = & git -C $taskRepo rev-parse HEAD
    Capture-Push '03-ready-to-push.png' $taskDialog
    [PushSmokeInput]::Click($taskDialog,635,517)
    Wait-PushCondition { (& git -C $taskRemote rev-parse refs/heads/main) -eq $taskHead }
    Wait-PushCondition { -not [PushSmokeInput]::IsWindow($taskDialog) -and [PushSmokeInput]::IsWindowEnabled($taskMain) }

    Start-Sleep -Milliseconds 700
    [PushSmokeInput]::Click($taskMain,100,620)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Type($taskMain,'Commit and Push through the native dialog')
    Start-Sleep -Milliseconds 250
    [PushSmokeInput]::Click($taskMain,219,864)
    Wait-PushCondition { (Find-PushDialog) -ne [IntPtr]::Zero -and (Read-PushLog).Contains('PUSH kind=PushSelection loaded=1') }
    $taskDialog = Find-PushDialog
    $taskCommitted = & git -C $taskRepo rev-parse HEAD
    if ($taskCommitted -eq $taskHead) { throw 'Commit and Push did not create a commit.' }
    if ((& git -C $taskRemote rev-parse refs/heads/main) -ne $taskHead) { throw 'Commit and Push sent the commit before the dialog action.' }
    Capture-Push '04-commit-and-push.png' $taskDialog
    [PushSmokeInput]::Click($taskDialog,635,517)
    Wait-PushCondition { (& git -C $taskRemote rev-parse refs/heads/main) -eq $taskCommitted }
    Wait-PushCondition { -not [PushSmokeInput]::IsWindow($taskDialog) -and [PushSmokeInput]::IsWindowEnabled($taskMain) }
    if ((& git -C $taskRepo status --porcelain)) { throw 'Commit and Push left unexpected changes.' }
    for ($taskCycle = 0; $taskCycle -lt 10; $taskCycle++) {
        $taskPlans = [regex]::Matches((Read-PushLog),'PUSH kind=PushPlan').Count
        [PushSmokeInput]::Key($taskMain,75,$true,$true)
        Wait-PushCondition { (Find-PushDialog) -ne [IntPtr]::Zero -and [regex]::Matches((Read-PushLog),'PUSH kind=PushPlan').Count -gt $taskPlans }
        $taskDialog = Find-PushDialog
        Capture-Push ('repeat-{0:D2}.png' -f $taskCycle) $taskDialog
        [PushSmokeInput]::Key($taskDialog,27)
        Wait-PushCondition { -not [PushSmokeInput]::IsWindow($taskDialog) -and [PushSmokeInput]::IsWindowEnabled($taskMain) }
        Start-Sleep -Milliseconds 100
        Record-PushMemory "repeat-$taskCycle"
    }
    foreach ($taskPause in @(1, 2, 2)) {
        Start-Sleep -Seconds $taskPause
        Record-PushMemory "idle-$($taskMemory.Count)"
    }
    $taskProcess.Refresh()
    [ordered]@{
        result = 'passed'; fixture = $taskFixture; commit = $taskCommitted
        direct_composition_disabled = $DisableDirectComposition.IsPresent
        snapshots_before_cancel = $taskSnapshotsBeforeCancel
        snapshots_after_cancel = $taskSnapshotsAfterCancel
        working_set_mib = [math]::Round($taskProcess.WorkingSet64 / 1MB,2)
        private_memory_mib = [math]::Round($taskProcess.PrivateMemorySize64 / 1MB,2)
        memory_samples = $taskMemory
    } | ConvertTo-Json -Depth 5 | Tee-Object -FilePath $taskResult
} catch {
    [ordered]@{ result = 'failed'; fixture = $taskFixture; error = $_.Exception.Message } | ConvertTo-Json | Set-Content -LiteralPath $taskResult
    throw
} finally {
    $taskDialog = Find-PushDialog
    if ($taskDialog -ne [IntPtr]::Zero) { [void][PushSmokeInput]::SendMessageW($taskDialog,0x10,[IntPtr]::Zero,[IntPtr]::Zero) }
    $taskProcess.Refresh()
    if (-not $taskProcess.HasExited) { [void]$taskProcess.CloseMainWindow() }
}
