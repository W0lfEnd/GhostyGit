$ErrorActionPreference = 'Stop'
if ($env:RUSTGIT_ISOLATED_DESKTOP -ne '1') {
    & (Join-Path $PSScriptRoot 'native-desktop.ps1') -TestScript $PSCommandPath -OutputPath 'artifacts/push-up-to-native-isolated.log'
    if ($LASTEXITCODE -ne 0) { throw 'The isolated Push All up to Here test failed.' }
    return
}

$taskRoot = Split-Path -Parent $PSScriptRoot
$taskFixture = Join-Path $taskRoot ('.references/push-up-to-' + [guid]::NewGuid().ToString('N'))
$taskArtifacts = Join-Path $taskRoot 'artifacts/push-up-to-smoke'
[IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
$taskResult = Join-Path $taskArtifacts 'result.json'
[ordered]@{ result = 'running'; fixture = $taskFixture } | ConvertTo-Json | Set-Content -LiteralPath $taskResult
$taskRepo = & python (Join-Path $PSScriptRoot 'create-push-fixture.py') $taskFixture
if ($LASTEXITCODE -ne 0) { throw 'Cannot create the isolated push fixture.' }
$taskRemote = Join-Path $taskFixture 'remote.git'
$taskData = Join-Path $taskFixture 'data'
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')

$taskSelected = Test-RejectedGit $taskRepo @('rev-parse','HEAD^')
$taskHead = Test-RejectedGit $taskRepo @('rev-parse','HEAD')
$taskBase = Test-RejectedGit $taskRemote @('rev-parse','refs/heads/main')
$taskIndex = Test-RejectedGit $taskRepo @('write-tree')
$taskDirtyPath = Join-Path $taskRepo 'src/main.rs'
$taskDirty = [IO.File]::ReadAllText($taskDirtyPath)
$taskShort = $taskSelected.Substring(0,8)
$taskPushTitle = 'Push Commits to push-fixture'

try {
    Start-Rejected 'push-up-to' -FileLog
    $event = "COMMIT_MENU action=PushUpTo id=$taskSelected"
    for ($attempt = 0; $attempt -lt 3; $attempt++) {
        $opened = [regex]::Matches((Read-RejectedLog),'COMMIT_MENU opened ').Count
        [PushSmokeInput]::RightClick($taskMain,620,161)
        Wait-Rejected { [regex]::Matches((Read-RejectedLog),'COMMIT_MENU opened ').Count -gt $opened }
        $entry = [regex]::Matches((Read-RejectedLog),"COMMIT_MENU opened index=1 id=$taskSelected x=([\d.]+) y=([\d.]+)")[-1]
        if (-not $entry) { throw 'The commit menu did not target the second row.' }
        $x = [int][double]$entry.Groups[1].Value
        $y = [int][double]$entry.Groups[2].Value
        Capture-Rejected '01-context-action.png' $taskMain
        # Row index 10 follows three separators.
        [PushSmokeInput]::Click($taskMain,($x + 65),($y + 5 + 10 * 24 + 3 * 9 + 12))
        Wait-Rejected {
            $log = Read-RejectedLog
            $log.Contains($event) -or $log.LastIndexOf('STATE kind=Snapshot ') -gt $entry.Index
        }
        if ((Read-RejectedLog).Contains($event)) { break }
    }
    if (-not (Read-RejectedLog).Contains($event)) { throw 'The commit menu did not open the revision push.' }
    Wait-Rejected {
        (Find-Rejected $taskPushTitle) -ne [IntPtr]::Zero -and
        (Read-RejectedLog) -match ('PUSH kind=PushSelection loaded=1 .*files=\["src[/\\]+main\.rs"\].*source=Some\("' + $taskShort + '"\)')
    }
    $taskPush = Find-Rejected $taskPushTitle
    Capture-Rejected '02-pinned-preview.png' $taskPush
    if ((Test-RejectedGit $taskRemote @('rev-parse','refs/heads/main')) -ne $taskBase) {
        throw 'Opening the preview changed the remote.'
    }

    [PushSmokeInput]::Key($taskPush,113)
    Start-Sleep -Milliseconds 120
    [PushSmokeInput]::Type($taskPush,'review-prefix')
    [PushSmokeInput]::Key($taskPush,13)
    Wait-Rejected {
        (Read-RejectedLog) -match ('PUSH kind=PushSelection loaded=1 .*branch: "review-prefix".*source=Some\("' + $taskShort + '"\)')
    }
    Capture-Rejected '03-retargeted-preview.png' $taskPush
    [PushSmokeInput]::Click($taskPush,635,517)
    Wait-Rejected {
        (Test-RejectedGit $taskRemote @('for-each-ref','--format=%(objectname)','refs/heads/review-prefix')) -eq $taskSelected
    }
    Wait-Rejected { (Find-Rejected $taskPushTitle) -eq [IntPtr]::Zero -and (Read-RejectedLog) -match 'FEEDBACK error=false message=' }
    if ((Test-RejectedGit $taskRemote @('rev-parse','refs/heads/main')) -ne $taskBase -or
        (Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $taskHead -or
        (Test-RejectedGit $taskRepo @('write-tree')) -ne $taskIndex -or
        (Test-RejectedGit $taskRepo @('config','branch.main.merge')) -ne 'refs/heads/main' -or
        [IO.File]::ReadAllText($taskDirtyPath) -ne $taskDirty) {
        throw 'The partial push changed local work, upstream, or the original destination.'
    }

    Wait-Rejected { [PushSmokeInput]::IsWindowEnabled($taskMain) }
    [PushSmokeInput]::Key($taskMain,75,$true,$true)
    Wait-Rejected {
        (Find-Rejected $taskPushTitle) -ne [IntPtr]::Zero -and
        (Read-RejectedLog) -match 'PUSH kind=PushSelection loaded=2 .*branch: "main".*source=Some\("main"\)'
    }
    $taskPush = Find-Rejected $taskPushTitle
    Capture-Rejected '04-ordinary-push.png' $taskPush
    [PushSmokeInput]::Key($taskPush,27)
    Wait-Rejected { (Find-Rejected $taskPushTitle) -eq [IntPtr]::Zero }
    [void][PushSmokeInput]::SendMessageW($taskMain,0x10,[IntPtr]::Zero,[IntPtr]::Zero)
    if (-not $taskProcess.WaitForExit(5000) -or $taskProcess.ExitCode -ne 0) {
        throw 'The push test did not close normally.'
    }
    [ordered]@{
        result = 'passed'
        fixture = $taskFixture
        selected = $taskSelected
        preview_excludes_later_commit = $true
        retarget_keeps_revision = $true
        pushes_selected_revision_only = $true
        local_work_and_upstream_unchanged = $true
        ordinary_push_uses_head = $true
    } | ConvertTo-Json | Tee-Object -FilePath $taskResult
} catch {
    if ($taskProcess -and -not $taskProcess.HasExited) { Capture-Rejected 'failure.png' $taskMain }
    [ordered]@{ result = 'failed'; fixture = $taskFixture; error = $_.Exception.Message } | ConvertTo-Json | Set-Content -LiteralPath $taskResult
    throw
} finally { Stop-Rejected }
