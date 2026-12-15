$ErrorActionPreference = 'Stop'
if ($env:RUSTGIT_ISOLATED_DESKTOP -ne '1') {
    & (Join-Path $PSScriptRoot 'native-desktop.ps1') -TestScript $PSCommandPath -OutputPath 'artifacts/history-edit-native.log'
    if ($LASTEXITCODE -ne 0) { throw 'The isolated commit history edit test failed.' }
    return
}

$taskRoot = Split-Path -Parent $PSScriptRoot
$taskFixture = Join-Path $taskRoot ('.references/history-edit-' + [guid]::NewGuid().ToString('N'))
$taskArtifacts = Join-Path $taskRoot 'artifacts/commit-history-edit-smoke'
[IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
$taskResult = Join-Path $taskArtifacts 'result.json'
[ordered]@{ result = 'running'; fixture = $taskFixture } | ConvertTo-Json | Set-Content -LiteralPath $taskResult
$taskRepo = & python (Join-Path $PSScriptRoot 'create-push-fixture.py') $taskFixture
if ($LASTEXITCODE -ne 0) { throw 'Cannot create the isolated history fixture.' }
$taskRemote = Join-Path $taskFixture 'remote.git'
$taskData = Join-Path $taskFixture 'data'
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')

[IO.File]::WriteAllText((Join-Path $taskRepo 'staged.txt'),"staged change`n")
$null = Test-RejectedGit $taskRepo @('add','staged.txt')
$taskHead = Test-RejectedGit $taskRepo @('rev-parse','HEAD')
$taskTarget = Test-RejectedGit $taskRepo @('rev-parse','HEAD^')
$taskTree = Test-RejectedGit $taskRepo @('rev-parse','HEAD^{tree}')
$taskBase = Test-RejectedGit $taskRemote @('rev-parse','main')
$taskUndoMessage = (Test-RejectedGit $taskRepo @('show','-s','--format=%B','HEAD')).TrimEnd()
$taskIndex = Test-RejectedGit $taskRepo @('write-tree')
$taskWorkingFile = Join-Path $taskRepo 'src/main.rs'
$taskWorking = [IO.File]::ReadAllText($taskWorkingFile)
$taskTitle = 'Edit Commit Message'

function Choose-HistoryAction([int]$Row,[int]$Item,[string]$Id,[string]$Action) {
    $wasHead = ($Row -eq 0).ToString().ToLowerInvariant()
    $event = "COMMIT_MENU action=$Action id=$Id"
    for ($attempt = 0; $attempt -lt 3; $attempt++) {
        $start = (Read-RejectedLog).Length
        [PushSmokeInput]::RightClick($taskMain,620,(135+$Row*26))
        $eligible = "COMMIT_MENU edit id=$Id head=$wasHead editable=true"
        Wait-Rejected {
            $log = (Read-RejectedLog).Substring($start)
            $log.Contains($eligible) -or $log.Contains('STATE kind=Snapshot ')
        }
        if (-not (Read-RejectedLog).Substring($start).Contains($eligible)) { continue }
        Start-Sleep -Milliseconds 120
        $entry = [regex]::Matches((Read-RejectedLog),"COMMIT_MENU opened index=$Row id=$Id x=([\d.]+) y=([\d.]+)")[-1]
        if (-not $entry) { throw "The menu opened for another commit during $Action." }
        $x = [int][double]$entry.Groups[1].Value
        $y = [int][double]$entry.Groups[2].Value
        $separators = if ($Item -eq 8) { 2 } else { 3 }
        [PushSmokeInput]::Click($taskMain,($x + 65),($y + 5 + $Item * 24 + $separators * 9 + 12))
        Wait-Rejected {
            $log = (Read-RejectedLog).Substring($start)
            $log.Contains($event) -or $log.Contains('STATE kind=Snapshot ')
        }
        if ((Read-RejectedLog).Substring($start).Contains($event)) { return }
    }
    throw "The menu closed during each attempt to run $Action."
}

try {
    Start-Rejected 'commit-history-edit' -FileLog
    [PushSmokeInput]::Click($taskMain,620,161)
    Wait-Rejected { (Read-RejectedLog).Contains("COMMIT_SELECTED index=1 id=$taskTarget") }
    [PushSmokeInput]::Key($taskMain,113)
    Wait-Rejected {
        (Read-RejectedLog).Contains("COMMIT_MESSAGE opened id=$taskTarget") -and
        [PushSmokeInput]::FindOwned($taskProcess.Id,$taskTitle,$taskMain) -ne [IntPtr]::Zero
    }
    $taskDialog = Find-Rejected $taskTitle
    if (-not [PushSmokeInput]::IsWindowEnabled($taskMain)) { throw 'The message editor unexpectedly disabled its owner.' }
    Capture-Rejected '01-message-initial.png' $taskDialog
    [PushSmokeInput]::Key($taskDialog,65,$false,$true)
    [PushSmokeInput]::Type($taskDialog,'Cancelled message')
    [PushSmokeInput]::Key($taskDialog,27)
    Wait-Rejected { (Find-Rejected $taskTitle) -eq [IntPtr]::Zero }
    if ((Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $taskHead) {
        throw 'Escape changed a commit.'
    }

    Choose-HistoryAction 1 9 $taskTarget 'Reword'
    Wait-Rejected { [PushSmokeInput]::FindOwned($taskProcess.Id,$taskTitle,$taskMain) -ne [IntPtr]::Zero }
    $taskDialog = Find-Rejected $taskTitle
    [PushSmokeInput]::Key($taskDialog,65,$false,$true)
    [PushSmokeInput]::Key($taskDialog,8)
    [PushSmokeInput]::Key($taskDialog,13,$false,$true)
    if (-not [PushSmokeInput]::IsWindow($taskDialog)) { throw 'An empty commit message was accepted.' }
    [PushSmokeInput]::Type($taskDialog,'Changed historical subject')
    [PushSmokeInput]::Key($taskDialog,13)
    [PushSmokeInput]::Key($taskDialog,13)
    [PushSmokeInput]::Type($taskDialog,'Changed body')
    Capture-Rejected '02-message-edited.png' $taskDialog
    [PushSmokeInput]::Click($taskDialog,235,152)
    Wait-Rejected { (Find-Rejected $taskTitle) -eq [IntPtr]::Zero -and (Read-RejectedLog).Contains('Commit message changed') }
    $taskNewHead = Test-RejectedGit $taskRepo @('rev-parse','HEAD')
    $taskNewTarget = Test-RejectedGit $taskRepo @('rev-parse','HEAD^')
    if ($taskNewHead -eq $taskHead -or $taskNewTarget -eq $taskTarget -or
        (Test-RejectedGit $taskRepo @('show','-s','--format=%B','HEAD^')).TrimEnd() -ne "Changed historical subject`n`nChanged body" -or
        (Test-RejectedGit $taskRepo @('rev-parse','HEAD^{tree}')) -ne $taskTree) {
        throw 'The reword did not preserve the tree and write the expected multiline message.'
    }
    Wait-Rejected { (Read-RejectedLog).Contains("COMMIT_SELECTED index=1 id=$taskNewTarget") }
    Capture-Rejected '03-reworded-selection.png' $taskMain

    Choose-HistoryAction 0 8 $taskNewHead 'Undo'
    Wait-Rejected { (Read-RejectedLog).Contains('Undo commit successful') }
    Wait-Rejected {
        $draft = Get-ChildItem -LiteralPath (Join-Path $taskData 'projects') -Filter '*.commit.json' -ErrorAction SilentlyContinue | Select-Object -First 1
        $stored = if ($draft) { (Read-RejectedText $draft.FullName) | ConvertFrom-Json }
        $stored -and $stored.message.TrimEnd() -eq $taskUndoMessage
    }
    if ((Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $taskNewTarget -or
        (Test-RejectedGit $taskRepo @('rev-parse','ORIG_HEAD')) -ne $taskNewHead -or
        (Test-RejectedGit $taskRepo @('write-tree')) -ne $taskIndex -or
        (Test-RejectedGit $taskRemote @('rev-parse','main')) -ne $taskBase -or
        [IO.File]::ReadAllText($taskWorkingFile) -ne $taskWorking) {
        throw 'Undo Commit did not restore its parent and preserve the index, worktree, and remote.'
    }
    Capture-Rejected '04-undo-restored-draft.png' $taskMain

    [PushSmokeInput]::Click($taskMain,620,135)
    [PushSmokeInput]::Key($taskMain,113)
    Wait-Rejected { [PushSmokeInput]::FindOwned($taskProcess.Id,$taskTitle,$taskMain) -ne [IntPtr]::Zero }
    $taskDialog = Find-Rejected $taskTitle
    [PushSmokeInput]::Key($taskDialog,65,$false,$true)
    [PushSmokeInput]::Type($taskDialog,'Keep these edits')
    $null = Test-RejectedGit $taskRepo @('switch','-c','stale-dialog-validation')
    [PushSmokeInput]::Key($taskDialog,13,$false,$true)
    Wait-Rejected { (Read-RejectedLog).Contains('COMMIT_MESSAGE validation error=The current branch changed.') }
    if ((Find-Rejected $taskTitle) -ne $taskDialog -or
        (Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $taskNewTarget) {
        throw 'A stale commit edit closed the dialog or changed the current branch tip.'
    }
    Capture-Rejected '05-stale-message-retained.png' $taskDialog
    [PushSmokeInput]::Key($taskDialog,27)
    Wait-Rejected { (Find-Rejected $taskTitle) -eq [IntPtr]::Zero }

    [void][PushSmokeInput]::SendMessageW($taskMain,0x10,[IntPtr]::Zero,[IntPtr]::Zero)
    if (-not $taskProcess.WaitForExit(5000) -or $taskProcess.ExitCode -ne 0) {
        throw 'The history edit test did not close normally.'
    }
    [ordered]@{
        result = 'passed'
        fixture = $taskFixture
        f2 = $true
        modeless_editor = $true
        cancel_preserves_history = $true
        rejects_blank_message = $true
        multiline_reword = $true
        focuses_rewritten_commit = $true
        undo_restores_draft = $true
        preserves_index_worktree_and_remote = $true
        stale_edit_keeps_dialog_open = $true
    } | ConvertTo-Json | Tee-Object -FilePath $taskResult
} catch {
    if ($taskProcess -and -not $taskProcess.HasExited) { Capture-Rejected 'failure.png' $taskMain }
    [ordered]@{ result = 'failed'; fixture = $taskFixture; error = $_.Exception.Message } | ConvertTo-Json | Set-Content -LiteralPath $taskResult
    throw
} finally { Stop-Rejected }
