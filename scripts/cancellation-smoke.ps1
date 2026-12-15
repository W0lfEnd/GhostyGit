$ErrorActionPreference = 'Stop'
$taskRoot = Split-Path -Parent $PSScriptRoot
$taskCargo = Join-Path $env:USERPROFILE '.cargo/bin/cargo.exe'
$taskBuild = & $taskCargo test --no-default-features --test process_cancellation --no-run --message-format=json
if ($LASTEXITCODE -ne 0) { throw 'Cannot build the local process fixture.' }
$taskHelper = $taskBuild | ForEach-Object { $_ | ConvertFrom-Json } |
    Where-Object { $_.reason -eq 'compiler-artifact' -and $_.target.name -eq 'process_cancellation' -and $_.executable } |
    Select-Object -Last 1 -ExpandProperty executable
if (-not $taskHelper -or -not (Test-Path -LiteralPath $taskHelper)) { throw 'The process fixture executable is unavailable.' }
$taskHelper = [System.IO.Path]::GetFullPath($taskHelper)

$taskFixture = Join-Path $taskRoot ('.references\cancellation-smoke-' + [guid]::NewGuid().ToString('N'))
$taskRepo = & python (Join-Path $PSScriptRoot 'create-push-fixture.py') $taskFixture
if ($LASTEXITCODE -ne 0) { throw 'Cannot create the isolated cancellation fixture.' }
& git -C $taskRepo remote remove origin
& git -C $taskRepo config protocol.ext.allow always
if ($LASTEXITCODE -ne 0) { throw 'Cannot configure the local fixture transport.' }
$taskMarker = Join-Path $taskFixture 'stall'
[System.IO.Directory]::CreateDirectory($taskMarker) | Out-Null
$taskArtifacts = Join-Path $taskRoot 'artifacts\cancellation-smoke'
[System.IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
$taskResult = Join-Path $taskArtifacts 'result.json'
[ordered]@{ result = 'running'; fixture = $taskFixture } | ConvertTo-Json | Set-Content -LiteralPath $taskResult
. (Join-Path $PSScriptRoot 'native-input.ps1')

function Escape-TransportPath([string] $Path) { return $Path.Replace('\','/').Replace('%','%%').Replace(' ','% ') }
$taskUrl = 'ext::' + (Escape-TransportPath $taskHelper) + ' --stall ' + (Escape-TransportPath $taskMarker)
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

function Read-CancellationLog {
    $reader = [System.IO.StreamReader]::new([System.IO.File]::Open($taskLog,[System.IO.FileMode]::Open,[System.IO.FileAccess]::Read,[System.IO.FileShare]::ReadWrite))
    try { return $reader.ReadToEnd() } finally { $reader.Dispose() }
}
function Wait-CancellationCondition([scriptblock] $Condition) {
    for ($attempt = 0; $attempt -lt 100; $attempt++) {
        $taskProcess.Refresh()
        if ($taskProcess.HasExited) { throw 'The client exited during the cancellation test.' }
        if (& $Condition) { return }
        Start-Sleep -Milliseconds 50
    }
    throw ('The cancellation test did not reach its expected state. Log: ' + (Read-CancellationLog))
}
function Find-CancellationWindow([string] $Title) { return [PushSmokeInput]::Find($taskProcess.Id,$Title) }
function Set-CancellationUrl([IntPtr] $Form,[string] $Url) {
    [PushSmokeInput]::Click($Form,180,108)
    Start-Sleep -Milliseconds 120
    [PushSmokeInput]::Key($Form,65,$false,$true)
    [PushSmokeInput]::Type($Form,$Url)
    Start-Sleep -Milliseconds 150
}

try {
    Wait-CancellationCondition { (Read-CancellationLog).Contains('STATE kind=Snapshot') }
    $taskMain = [PushSmokeInput]::FindMain($taskProcess.Id)
    [PushSmokeInput]::Key($taskMain,75,$true,$true)
    Wait-CancellationCondition { (Find-CancellationWindow 'Push Commits to push-fixture') -ne [IntPtr]::Zero -and (Read-CancellationLog).Contains('PUSH kind=PushPlan') }
    $taskPush = Find-CancellationWindow 'Push Commits to push-fixture'
    Start-Sleep -Milliseconds 250
    [PushSmokeInput]::Click($taskPush,105,60)
    Wait-CancellationCondition { (Find-CancellationWindow 'Define Remote') -ne [IntPtr]::Zero }
    $taskForm = Find-CancellationWindow 'Define Remote'
    Set-CancellationUrl $taskForm $taskUrl
    [PushSmokeInput]::Click($taskForm,270,182)
    Wait-CancellationCondition { (Test-Path -LiteralPath (Join-Path $taskMarker 'parent.pid')) -and (Test-Path -LiteralPath (Join-Path $taskMarker 'child.pid')) }
    $taskParentId = [int](Get-Content -LiteralPath (Join-Path $taskMarker 'parent.pid'))
    $taskChildId = [int](Get-Content -LiteralPath (Join-Path $taskMarker 'child.pid'))
    $taskParent = Get-Process -Id $taskParentId
    $taskChild = Get-Process -Id $taskChildId
    foreach ($taskOwned in @($taskParent,$taskChild)) {
        if (-not [string]::Equals([System.IO.Path]::GetFullPath($taskOwned.Path),$taskHelper,[System.StringComparison]::OrdinalIgnoreCase)) {
            throw 'A fixture process has the wrong executable.'
        }
        $null = $taskOwned.Handle
    }
    & (Join-Path $PSScriptRoot 'capture-window.ps1') -ProcessId $taskProcess.Id -WindowHandle $taskForm.ToInt64() -OutputPath (Join-Path $taskArtifacts '01-checking-url.png')
    $taskTimer = [System.Diagnostics.Stopwatch]::StartNew()
    [PushSmokeInput]::Key($taskForm,27)
    Wait-CancellationCondition { $taskParent.HasExited -and $taskChild.HasExited -and -not [PushSmokeInput]::IsWindow($taskForm) -and [PushSmokeInput]::IsWindowEnabled($taskPush) }
    $taskCancelMs = $taskTimer.ElapsedMilliseconds
    if ($taskCancelMs -gt 2000) { throw 'The cancelled Git read did not stop promptly.' }
    if ((& git -C $taskRepo remote)) { throw 'The cancelled URL check added a remote.' }
    & (Join-Path $PSScriptRoot 'capture-window.ps1') -ProcessId $taskProcess.Id -WindowHandle $taskPush.ToInt64() -OutputPath (Join-Path $taskArtifacts '02-cancelled.png')

    [PushSmokeInput]::Click($taskPush,105,60)
    Wait-CancellationCondition { (Find-CancellationWindow 'Define Remote') -ne [IntPtr]::Zero }
    $taskForm = Find-CancellationWindow 'Define Remote'
    $taskRemote = Join-Path $taskFixture 'remote.git'
    Set-CancellationUrl $taskForm $taskRemote
    $taskTimer.Restart()
    [PushSmokeInput]::Click($taskForm,270,182)
    Wait-CancellationCondition { -not [PushSmokeInput]::IsWindow($taskForm) -and (Read-CancellationLog).Contains('remote: "origin"') }
    $taskNextMs = $taskTimer.ElapsedMilliseconds
    if ($taskNextMs -gt 2000) { throw 'The next Git operation waited for the cancelled read.' }
    if ((& git -C $taskRepo remote get-url origin) -ne $taskRemote) { throw 'The next operation added the wrong remote.' }
    & (Join-Path $PSScriptRoot 'capture-window.ps1') -ProcessId $taskProcess.Id -WindowHandle $taskPush.ToInt64() -OutputPath (Join-Path $taskArtifacts '03-next-operation.png')
    [ordered]@{ result = 'passed'; fixture = $taskFixture; helper = $taskHelper; parent_id = $taskParentId; child_id = $taskChildId; cancellation_ms = $taskCancelMs; next_operation_ms = $taskNextMs; both_helpers_exited = $true } |
        ConvertTo-Json | Tee-Object -FilePath $taskResult
} catch {
    [ordered]@{ result = 'failed'; fixture = $taskFixture; error = $_.Exception.Message } | ConvertTo-Json | Set-Content -LiteralPath $taskResult
    throw
} finally {
    [System.IO.File]::WriteAllText((Join-Path $taskMarker 'stop'),'cleanup')
    foreach ($taskTitle in @('Define Remote','Push Commits to push-fixture')) {
        $taskHandle = Find-CancellationWindow $taskTitle
        if ($taskHandle -ne [IntPtr]::Zero) { [void][PushSmokeInput]::SendMessageW($taskHandle,0x10,[IntPtr]::Zero,[IntPtr]::Zero) }
    }
    $taskProcess.Refresh()
    if (-not $taskProcess.HasExited) { [void]$taskProcess.CloseMainWindow() }
}
