$ErrorActionPreference = 'Stop'
$taskRoot = Split-Path -Parent $PSScriptRoot
$taskFixture = Join-Path $taskRoot ('.references\push-target-smoke-' + [guid]::NewGuid().ToString('N'))
$taskArtifacts = Join-Path $taskRoot 'artifacts\push-target-smoke'
[System.IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
$taskRepo = & python (Join-Path $PSScriptRoot 'create-push-fixture.py') $taskFixture
if ($LASTEXITCODE -ne 0) { throw 'Cannot create the isolated push fixture.' }
$taskRemote = Join-Path $taskFixture 'remote.git'
$taskResult = Join-Path $taskArtifacts 'result.json'
[ordered]@{ result = 'running'; fixture = $taskFixture } | ConvertTo-Json | Set-Content -LiteralPath $taskResult
. (Join-Path $PSScriptRoot 'native-input.ps1')

$taskLog = Join-Path $taskArtifacts 'events.log'
$taskInfo = [System.Diagnostics.ProcessStartInfo]::new()
$taskInfo.FileName = Join-Path $taskRoot 'target\release\ghostygit.exe'
$taskInfo.ArgumentList.Add($taskRepo)
$taskInfo.Environment['RUSTGIT_WATCH_DIAGNOSTICS'] = '1'
$taskInfo.Environment['RUSTGIT_PUSH_DIAGNOSTICS'] = '1'
$taskInfo.Environment['RUSTGIT_DATA_DIR'] = $taskFixture + '-app-data'
$taskInfo.UseShellExecute = $false
$taskInfo.RedirectStandardError = $true
$taskProcess = [System.Diagnostics.Process]::Start($taskInfo)
$taskLogStream = [System.IO.FileStream]::new($taskLog,[System.IO.FileMode]::Create,[System.IO.FileAccess]::Write,[System.IO.FileShare]::ReadWrite,1,$true)
$taskCopy = $taskProcess.StandardError.BaseStream.CopyToAsync($taskLogStream)

function Read-TargetLog {
    $reader = [System.IO.StreamReader]::new([System.IO.File]::Open($taskLog,[System.IO.FileMode]::Open,[System.IO.FileAccess]::Read,[System.IO.FileShare]::ReadWrite))
    try { return $reader.ReadToEnd() } finally { $reader.Dispose() }
}
function Wait-TargetCondition([scriptblock] $Condition) {
    for ($attempt = 0; $attempt -lt 100; $attempt++) {
        $taskProcess.Refresh()
        if ($taskProcess.HasExited) { throw 'The client exited during the target test.' }
        if (& $Condition) { return }
        Start-Sleep -Milliseconds 100
    }
    throw ('The target test did not reach its expected state. Log: ' + (Read-TargetLog))
}
function Find-TargetPush { return [PushSmokeInput]::Find($taskProcess.Id,'Push Commits to push-fixture') }
function Find-RemoteForm { return [PushSmokeInput]::Find($taskProcess.Id,'Define Remote') }
function Last-TargetState {
    $records = [regex]::Matches((Read-TargetLog),'PUSH kind=PushPlan[^\r\n]*')
    if ($records.Count -eq 0) { return '' }
    return $records[$records.Count - 1].Value
}
function Capture-Target([string] $Name,[IntPtr] $Handle) {
    Start-Sleep -Milliseconds 250
    & (Join-Path $PSScriptRoot 'capture-window.ps1') -ProcessId $taskProcess.Id -WindowHandle $Handle.ToInt64() -OutputPath (Join-Path $taskArtifacts $Name)
}
function Type-RemoteField([IntPtr] $Handle,[int] $Y,[string] $Text) {
    [PushSmokeInput]::Click($Handle,180,$Y)
    Start-Sleep -Milliseconds 120
    [PushSmokeInput]::Key($Handle,65,$false,$true)
    [PushSmokeInput]::Type($Handle,$Text)
    Start-Sleep -Milliseconds 150
}

try {
    Wait-TargetCondition { (Read-TargetLog).Contains('STATE kind=Snapshot') }
    $taskMain = [PushSmokeInput]::FindMain($taskProcess.Id)
    $taskOriginal = & git -C $taskRemote rev-parse refs/heads/main
    $taskHead = & git -C $taskRepo rev-parse HEAD
    [PushSmokeInput]::Key($taskMain,75,$true,$true)
    Wait-TargetCondition { (Find-TargetPush) -ne [IntPtr]::Zero -and (Read-TargetLog).Contains('PUSH kind=PushSelection loaded=2') }
    $taskPush = Find-TargetPush
    [PushSmokeInput]::Key($taskPush,113)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Type($taskPush,'discarded-branch')
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Key($taskPush,27)
    if (-not [PushSmokeInput]::IsWindow($taskPush)) { throw 'Escape closed Push instead of cancelling target editing.' }
    [PushSmokeInput]::Key($taskPush,113)
    Start-Sleep -Milliseconds 150
    Capture-Target '01-target-editor.png' $taskPush
    [PushSmokeInput]::Type($taskPush,'review branch')
    Start-Sleep -Milliseconds 250
    Capture-Target '02-set-upstream.png' $taskPush
    [PushSmokeInput]::Click($taskPush,290,60)
    [PushSmokeInput]::Key($taskPush,13)
    Wait-TargetCondition { (Last-TargetState).Contains('branch: "review-branch"') }
    Capture-Target '03-new-target.png' $taskPush
    [PushSmokeInput]::Click($taskPush,635,517)
    Wait-TargetCondition { (& git -C $taskRemote for-each-ref --format='%(objectname)' refs/heads/review-branch) -eq $taskHead }
    Wait-TargetCondition { -not [PushSmokeInput]::IsWindow($taskPush) -and [PushSmokeInput]::IsWindowEnabled($taskMain) }
    if ((& git -C $taskRemote rev-parse refs/heads/main) -ne $taskOriginal) { throw 'The target edit pushed the wrong branch.' }
    Wait-TargetCondition { (& git -C $taskRepo config branch.main.merge) -eq 'refs/heads/review-branch' }

    & git -C $taskRepo remote remove origin
    if ($LASTEXITCODE -ne 0) { throw 'Cannot remove the fixture remote.' }
    Start-Sleep -Milliseconds 400
    [PushSmokeInput]::Key($taskMain,75,$true,$true)
    Wait-TargetCondition { (Find-TargetPush) -ne [IntPtr]::Zero -and (Last-TargetState).Contains('target=None') }
    $taskPush = Find-TargetPush
    Capture-Target '04-no-remotes.png' $taskPush
    [PushSmokeInput]::Click($taskPush,105,60)
    Wait-TargetCondition { (Find-RemoteForm) -ne [IntPtr]::Zero }
    $taskForm = Find-RemoteForm
    if ([PushSmokeInput]::IsWindowEnabled($taskPush) -or [PushSmokeInput]::IsWindowEnabled($taskMain)) { throw 'Define Remote did not preserve nested modality.' }
    Capture-Target '05-define-remote.png' $taskForm
    [PushSmokeInput]::Click($taskForm,270,182)
    Wait-TargetCondition { (Read-TargetLog).Contains('REMOTE state=invalid field=Url') }
    Capture-Target '06-empty-url.png' $taskForm
    Type-RemoteField $taskForm 108 (Join-Path $taskFixture 'missing.git')
    [PushSmokeInput]::Click($taskForm,270,182)
    Wait-TargetCondition { (Read-TargetLog).Contains('REMOTE state=access-failed') }
    if ((& git -C $taskRepo remote)) { throw 'An invalid URL changed the remote configuration.' }
    [PushSmokeInput]::Key($taskForm,27)
    Wait-TargetCondition { -not [PushSmokeInput]::IsWindow($taskForm) -and [PushSmokeInput]::IsWindowEnabled($taskPush) }
    if ([PushSmokeInput]::IsWindowEnabled($taskMain)) { throw 'Closing Define Remote enabled the wrong owner.' }

    [PushSmokeInput]::Click($taskPush,105,60)
    Wait-TargetCondition { (Find-RemoteForm) -ne [IntPtr]::Zero }
    $taskForm = Find-RemoteForm
    Type-RemoteField $taskForm 68 'cancelled'
    Type-RemoteField $taskForm 108 $taskRemote
    [PushSmokeInput]::Click($taskForm,270,182)
    [PushSmokeInput]::Key($taskForm,27)
    Wait-TargetCondition { -not [PushSmokeInput]::IsWindow($taskForm) -and [PushSmokeInput]::IsWindowEnabled($taskPush) }

    [PushSmokeInput]::Click($taskPush,105,60)
    Wait-TargetCondition { (Find-RemoteForm) -ne [IntPtr]::Zero }
    $taskForm = Find-RemoteForm
    Type-RemoteField $taskForm 68 'backup'
    Type-RemoteField $taskForm 108 $taskRemote
    [PushSmokeInput]::Click($taskForm,24,142)
    [PushSmokeInput]::Click($taskForm,270,182)
    Wait-TargetCondition { -not [PushSmokeInput]::IsWindow($taskForm) -and (Last-TargetState).Contains('remote: "backup"') }
    if ((& git -C $taskRepo for-each-ref --format='%(refname)' refs/remotes/backup/)) { throw 'The unchecked Fetch remote option still fetched references.' }
    if (@(& git -C $taskRepo remote) -contains 'cancelled') { throw 'Cancelling URL validation still added the remote.' }
    Capture-Target '07-added-without-fetch.png' $taskPush

    [PushSmokeInput]::Click($taskPush,85,60)
    Capture-Target '08-remote-selector.png' $taskPush
    [PushSmokeInput]::Key($taskPush,40)
    [PushSmokeInput]::Key($taskPush,13)
    Wait-TargetCondition { (Find-RemoteForm) -ne [IntPtr]::Zero }
    $taskForm = Find-RemoteForm
    Type-RemoteField $taskForm 108 $taskRemote
    [PushSmokeInput]::Click($taskForm,270,182)
    Wait-TargetCondition { -not [PushSmokeInput]::IsWindow($taskForm) -and (Last-TargetState).Contains('remote: "origin"') }
    if ((& git -C $taskRepo rev-parse refs/remotes/origin/main) -ne $taskOriginal) { throw 'Fetch remote did not load the new remote references.' }
    [PushSmokeInput]::Click($taskPush,85,60)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Key($taskPush,38)
    [PushSmokeInput]::Key($taskPush,13)
    Wait-TargetCondition { (Last-TargetState).Contains('remote: "backup"') }
    Capture-Target '09-selected-remote.png' $taskPush
    [PushSmokeInput]::Key($taskPush,27)
    Wait-TargetCondition { -not [PushSmokeInput]::IsWindow($taskPush) -and [PushSmokeInput]::IsWindowEnabled($taskMain) }
    $taskProcess.Refresh()
    [ordered]@{ result = 'passed'; fixture = $taskFixture; working_set_mib = [math]::Round($taskProcess.WorkingSet64 / 1MB,2); private_memory_mib = [math]::Round($taskProcess.PrivateMemorySize64 / 1MB,2) } | ConvertTo-Json | Tee-Object -FilePath $taskResult
} catch {
    [ordered]@{ result = 'failed'; fixture = $taskFixture; error = $_.Exception.Message } | ConvertTo-Json | Set-Content -LiteralPath $taskResult
    throw
} finally {
    foreach ($taskTitle in @('Define Remote','Push Commits to push-fixture')) {
        $taskHandle = [PushSmokeInput]::Find($taskProcess.Id,$taskTitle)
        if ($taskHandle -ne [IntPtr]::Zero) { [void][PushSmokeInput]::SendMessageW($taskHandle,0x10,[IntPtr]::Zero,[IntPtr]::Zero) }
    }
    $taskProcess.Refresh()
    if (-not $taskProcess.HasExited) { [void]$taskProcess.CloseMainWindow() }
}
