$ErrorActionPreference = 'Stop'
$taskRoot = Split-Path -Parent $PSScriptRoot
$taskFixture = Join-Path $taskRoot ('.references\force-push-smoke-' + [guid]::NewGuid().ToString('N'))
$taskRepo = & python (Join-Path $PSScriptRoot 'create-push-fixture.py') $taskFixture
if ($LASTEXITCODE -ne 0) { throw 'Cannot create the isolated Force Push fixture.' }
$taskRemote = Join-Path $taskFixture 'remote.git'
$taskOther = Join-Path $taskFixture 'other'
& git clone --quiet $taskRemote $taskOther
& git -C $taskOther config user.name 'Force Push Test'
& git -C $taskOther config user.email 'force@example.invalid'
& git -C $taskOther config commit.gpgsign false
& git -C $taskOther switch -c review-branch
[System.IO.File]::WriteAllText((Join-Path $taskOther 'remote-only.txt'),"A remote commit to replace.`n")
& git -C $taskOther add remote-only.txt
& git -C $taskOther commit --quiet -m 'Remote divergent commit'
& git -C $taskOther push --quiet origin review-branch
& git -C $taskRepo fetch --quiet origin
& git -C $taskRepo config remote.origin.push 'refs/heads/main:refs/heads/review-branch'
if ($LASTEXITCODE -ne 0) { throw 'Cannot configure the isolated Force Push target.' }
$taskOriginal = & git -C $taskRemote rev-parse refs/heads/review-branch
$taskHead = & git -C $taskRepo rev-parse HEAD
$taskProtected = & git -C $taskRemote rev-parse refs/heads/main
$taskArtifacts = Join-Path $taskRoot 'artifacts\force-push-smoke'
[System.IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
$taskData = Join-Path $taskFixture 'app-data'
$taskResult = Join-Path $taskArtifacts 'result.json'
[ordered]@{ result = 'running'; fixture = $taskFixture } | ConvertTo-Json | Set-Content -LiteralPath $taskResult
. (Join-Path $PSScriptRoot 'native-input.ps1')

function Start-ForceClient([string] $Stage) {
    $script:taskLog = Join-Path $taskArtifacts ($Stage + '.log')
    $info = [System.Diagnostics.ProcessStartInfo]::new()
    $info.FileName = Join-Path $taskRoot 'target\release\ghostygit.exe'
    $info.ArgumentList.Add($taskRepo)
    $info.Environment['RUSTGIT_WATCH_DIAGNOSTICS'] = '1'
    $info.Environment['RUSTGIT_PUSH_DIAGNOSTICS'] = '1'
    $info.Environment['RUSTGIT_DATA_DIR'] = $taskData
    $info.UseShellExecute = $false
    $info.RedirectStandardError = $true
    $script:taskProcess = [System.Diagnostics.Process]::Start($info)
    $script:taskStream = [System.IO.FileStream]::new($taskLog,[System.IO.FileMode]::Create,[System.IO.FileAccess]::Write,[System.IO.FileShare]::ReadWrite,1,$true)
    $script:taskCopy = $taskProcess.StandardError.BaseStream.CopyToAsync($taskStream)
    Wait-Force { (Read-ForceLog).Contains('STATE kind=Snapshot') }
    $script:taskMain = [PushSmokeInput]::FindMain($taskProcess.Id)
    Capture-Force ($Stage + '-main.png') $taskMain
}
function Read-ForceLog {
    $reader = [System.IO.StreamReader]::new([System.IO.File]::Open($taskLog,[System.IO.FileMode]::Open,[System.IO.FileAccess]::Read,[System.IO.FileShare]::ReadWrite))
    try { return $reader.ReadToEnd() } finally { $reader.Dispose() }
}
function Find-Force([string] $Title) { return [PushSmokeInput]::Find($taskProcess.Id,$Title) }
function Wait-Force([scriptblock] $Condition) {
    for ($attempt = 0; $attempt -lt 120; $attempt++) {
        $taskProcess.Refresh()
        if ($taskProcess.HasExited) { throw 'The Force Push client exited.' }
        if (& $Condition) { return }
        Start-Sleep -Milliseconds 50
    }
    throw ('The Force Push test did not reach its expected state. Condition: ' + $Condition.ToString() + '. Log: ' + (Read-ForceLog))
}
function Capture-Force([string] $Name, [IntPtr] $Handle) {
    Start-Sleep -Milliseconds 250
    & (Join-Path $PSScriptRoot 'capture-window.ps1') -ProcessId $taskProcess.Id -WindowHandle $Handle.ToInt64() -OutputPath (Join-Path $taskArtifacts $Name)
}
function Open-ForcePush {
    $taskSelections = [regex]::Matches((Read-ForceLog),'PUSH kind=PushSelection').Count
    [PushSmokeInput]::Click($taskMain,600,134)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Key($taskMain,75,$true,$true)
    Wait-Force { (Find-Force 'Push Commits to push-fixture') -ne [IntPtr]::Zero -and [regex]::Matches((Read-ForceLog),'PUSH kind=PushSelection').Count -gt $taskSelections }
    $script:taskPush = Find-Force 'Push Commits to push-fixture'
    Capture-Force 'ready-push.png' $taskPush
}
function Open-ForceMenu {
    [PushSmokeInput]::Click($taskPush,685,517)
    Wait-Force { (Find-Force 'Push options') -ne [IntPtr]::Zero }
    $script:taskMenu = Find-Force 'Push options'
    Start-Sleep -Milliseconds 150
}
function Open-ForceConfirmation {
    Open-ForceMenu
    [PushSmokeInput]::Key($taskMenu,13)
    Wait-Force { (Find-Force 'Force Push') -ne [IntPtr]::Zero }
    $script:taskConfirm = Find-Force 'Force Push'
    Start-Sleep -Milliseconds 150
}
function Stop-ForceClient {
    if (-not $taskProcess) { return }
    foreach ($title in @('Force Push','Push options','Push Commits to push-fixture')) {
        $handle = Find-Force $title
        if ($handle -ne [IntPtr]::Zero) { [void][PushSmokeInput]::SendMessageW($handle,0x10,[IntPtr]::Zero,[IntPtr]::Zero) }
    }
    $taskProcess.Refresh()
    if (-not $taskProcess.HasExited) { [void]$taskProcess.CloseMainWindow() }
    if (-not $taskProcess.WaitForExit(5000)) { throw 'The isolated Force Push client did not close.' }
    $null = $taskCopy.GetAwaiter().GetResult()
    $taskStream.Dispose()
}

try {
    Start-ForceClient 'first-run'
    Open-ForcePush
    Open-ForceMenu
    Capture-Force '01-enabled-menu.png' $taskMenu
    [PushSmokeInput]::Key($taskMenu,13)
    Wait-Force { (Find-Force 'Force Push') -ne [IntPtr]::Zero }
    $taskConfirm = Find-Force 'Force Push'
    if ([PushSmokeInput]::IsWindowEnabled($taskPush)) { throw 'Force Push did not disable its owner.' }
    if ([PushSmokeInput]::GetWindow($taskConfirm,4) -ne $taskPush) { throw 'Force Push has the wrong native owner.' }
    Capture-Force '02-confirmation.png' $taskConfirm
    [PushSmokeInput]::Click($taskConfirm,68,121)
    [PushSmokeInput]::Key($taskConfirm,27)
    Wait-Force { -not [PushSmokeInput]::IsWindow($taskConfirm) -and [PushSmokeInput]::IsWindowEnabled($taskPush) }
    if ((& git -C $taskRemote rev-parse refs/heads/review-branch) -ne $taskOriginal) { throw 'Cancel changed the remote branch.' }
    if ((Get-ChildItem -LiteralPath $taskData -Filter '*.json' -Recurse -ErrorAction SilentlyContinue)) { throw 'Cancel saved a silent Force Push target.' }

    Open-ForceConfirmation
    Capture-Force '03-confirmation-again.png' $taskConfirm
    [PushSmokeInput]::Click($taskConfirm,68,121)
    [PushSmokeInput]::Click($taskConfirm,260,170)
    Wait-Force { (& git -C $taskRemote rev-parse refs/heads/review-branch) -eq $taskHead }
    Wait-Force { -not [PushSmokeInput]::IsWindow($taskPush) -and [PushSmokeInput]::IsWindowEnabled($taskMain) }
    if ((& git -C $taskRemote rev-parse refs/heads/main) -ne $taskProtected) { throw 'Force Push changed the protected main target.' }
    $taskSaved = @(Get-ChildItem -LiteralPath $taskData -Filter '*.json' -Recurse)
    if ($taskSaved.Count -ne 1) { throw 'Force Push did not save one project preference file.' }
    Stop-ForceClient

    & git -C $taskRepo add src/main.rs
    & git -C $taskRepo commit --quiet -m 'Push after restarting the native client'
    $taskNext = & git -C $taskRepo rev-parse HEAD
    Start-ForceClient 'second-run'
    Open-ForcePush
    Open-ForceMenu
    Capture-Force '04-remembered-menu.png' $taskMenu
    [PushSmokeInput]::Key($taskMenu,13)
    Wait-Force { (& git -C $taskRemote rev-parse refs/heads/review-branch) -eq $taskNext }
    if ((Find-Force 'Force Push') -ne [IntPtr]::Zero) { throw 'The remembered target still opened a confirmation.' }
    Wait-Force { -not [PushSmokeInput]::IsWindow($taskPush) }
    Wait-Force { (Read-ForceLog).Contains('STATE kind=Mutation') }
    Capture-Force '05-after-push.png' $taskMain

    Open-ForcePush
    [PushSmokeInput]::Click($taskPush,170,60)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Type($taskPush,'main')
    [PushSmokeInput]::Key($taskPush,13)
    Wait-Force { (Read-ForceLog).Contains('branch: "main"') }
    Start-Sleep -Milliseconds 200
    Open-ForceMenu
    Capture-Force '05-protected-menu.png' $taskMenu
    [PushSmokeInput]::Key($taskMenu,13)
    Start-Sleep -Milliseconds 200
    if ((Find-Force 'Force Push') -ne [IntPtr]::Zero -or -not [PushSmokeInput]::IsWindow($taskMenu)) { throw 'The protected main target accepted Force Push.' }
    [PushSmokeInput]::Key($taskMenu,27)
    Wait-Force { -not [PushSmokeInput]::IsWindow($taskMenu) }
    if ((& git -C $taskRemote rev-parse refs/heads/main) -ne $taskProtected) { throw 'The protected target changed.' }
    Capture-Force '06-protected-target.png' $taskPush
    [PushSmokeInput]::Click($taskPush,127,60)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Type($taskPush,'another-review')
    [PushSmokeInput]::Key($taskPush,13)
    Wait-Force { (Read-ForceLog).Contains('branch: "another-review"') }
    Start-Sleep -Milliseconds 200
    Open-ForceConfirmation
    Capture-Force '07-other-target-confirmation.png' $taskConfirm
    [PushSmokeInput]::Key($taskConfirm,27)
    Wait-Force { -not [PushSmokeInput]::IsWindow($taskConfirm) }
    $taskUnexpected = & git -C $taskRemote show-ref --verify --quiet refs/heads/another-review
    if ($LASTEXITCODE -eq 0) { throw 'Cancelling another target created its remote branch.' }
    [ordered]@{ result='passed'; fixture=$taskFixture; cancelled_remote_unchanged=$true; cancelled_choice_not_saved=$true; divergent_remote_replaced=$true; remembered_after_restart=$true; other_target_still_confirms=$true; protected_main_unchanged=$true; original_remote=$taskOriginal; pushed=$taskHead; pushed_after_restart=$taskNext } |
        ConvertTo-Json | Tee-Object -FilePath $taskResult
} catch {
    [ordered]@{ result='failed'; fixture=$taskFixture; error=$_.Exception.Message; stack=$_.ScriptStackTrace } | ConvertTo-Json | Set-Content -LiteralPath $taskResult
    throw
} finally { Stop-ForceClient }
