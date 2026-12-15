$ErrorActionPreference = 'Stop'
if ($env:RUSTGIT_ISOLATED_DESKTOP -ne '1') {
    & (Join-Path $PSScriptRoot 'native-desktop.ps1') -TestScript $PSCommandPath -OutputPath 'artifacts/reword-log-focus-native.log'
    if ($LASTEXITCODE -ne 0) { throw 'The isolated Log focus test failed.' }
    return
}

$taskRoot = Split-Path -Parent $PSScriptRoot
$taskRepo = Join-Path $taskRoot ('.references/reword-log-focus-' + [guid]::NewGuid().ToString('N'))
$taskArtifacts = Join-Path $taskRoot 'artifacts/reword-log-focus-smoke'
$taskData = $taskRepo + '-data'
$taskResult = Join-Path $taskArtifacts 'result.json'
[IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
[ordered]@{ result = 'running'; fixture = $taskRepo } | ConvertTo-Json | Set-Content -LiteralPath $taskResult
$env:RUSTGIT_HISTORY_DIAGNOSTICS = '1'
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')

@'
from pathlib import Path
import subprocess
import sys

root = Path(sys.argv[1])
root.mkdir(parents=True)

def git(*args, **kwargs):
    subprocess.run(["git", "-C", str(root), *args], check=True, capture_output=True, **kwargs)

git("init", "--initial-branch=main")
git("config", "user.name", "Fixture")
git("config", "user.email", "fixture@example.invalid")
git("config", "commit.gpgsign", "false")
git("config", "core.autocrlf", "false")
stream = bytearray()

def commit(branch, mark, date, subject, parent=None):
    message = subject.encode()
    stream.extend(f"commit refs/heads/{branch}\nmark :{mark}\ncommitter Fixture <fixture@example.invalid> {date} +0000\ndata {len(message)}\n".encode())
    stream.extend(message + b"\n")
    if parent:
        stream.extend(f"from :{parent}\n".encode())
    stream.extend(b"\n")

commit("main", 1, 1700000001, "Base")
commit("main", 2, 1700000002, "Focus target", 1)
commit("main", 3, 1700000003, "Current tip", 2)
for index in range(216):
    commit("later", 4 + index, 2100000000 + index, f"Later {index}", 1 if index == 0 else 3 + index)
git("fast-import", "--quiet", input=stream + b"done\n")
git("reset", "--hard", "HEAD")
'@ | python - $taskRepo
if ($LASTEXITCODE -ne 0) { throw 'Cannot create the isolated Log fixture.' }

function Search-Log([string]$Text) {
    [PushSmokeInput]::Click($taskMain,450,102)
    [PushSmokeInput]::Key($taskMain,65,$false,$true)
    if ($Text) { [PushSmokeInput]::Type($taskMain,$Text) } else { [PushSmokeInput]::Key($taskMain,8) }
    Wait-Rejected { (Read-RejectedLog).Contains("LOG_FILTER text=`"$Text`" regex=") }
}

try {
    $taskOld = Test-RejectedGit $taskRepo @('rev-parse','HEAD^')
    Start-Rejected 'reword-log-focus' -FileLog
    Search-Log 'Focus target'
    [PushSmokeInput]::Click($taskMain,620,135)
    Wait-Rejected { (Read-RejectedLog).Contains("COMMIT_SELECTED index=0 id=$taskOld") }
    [PushSmokeInput]::Key($taskMain,113)
    Wait-Rejected { [PushSmokeInput]::FindOwned($taskProcess.Id,'Edit Commit Message',$taskMain) -ne [IntPtr]::Zero }
    $taskDialog = Find-Rejected 'Edit Commit Message'
    Search-Log ''
    [PushSmokeInput]::Key($taskDialog,65,$false,$true)
    [PushSmokeInput]::Type($taskDialog,'Rewritten focus target')
    [PushSmokeInput]::Key($taskDialog,13,$false,$true)
    Wait-Rejected { (Read-RejectedLog).Contains('Commit message changed') }
    $taskNew = Test-RejectedGit $taskRepo @('rev-parse','HEAD^')
    if ($taskNew -eq $taskOld) { throw 'The commit was not rewritten.' }
    Wait-Rejected { (Read-RejectedLog).Contains("COMMIT_SELECTED index=217 id=$taskNew") }
    Capture-Rejected '01-deep-reword-focus.png' $taskMain

    $taskLater = Test-RejectedGit $taskRepo @('rev-parse','later')
    $taskTree = Test-RejectedGit $taskRepo @('rev-parse','later^{tree}')
    $env:GIT_AUTHOR_DATE = '2038-01-01T00:00:00Z'
    $env:GIT_COMMITTER_DATE = '2038-01-01T00:00:00Z'
    $taskAdded = Test-RejectedGit $taskRepo @('commit-tree',$taskTree,'-p',$taskLater,'-m','Refresh side branch')
    $null = Test-RejectedGit $taskRepo @('update-ref','refs/heads/later',$taskAdded,$taskLater)
    Wait-Rejected { (Read-RejectedLog) -match "HISTORY loaded=220 cached_pages=[12] cached_bytes=\d+ selected_row=218 selected_id=$taskNew" }
    Capture-Rejected '02-deep-focus-after-refresh.png' $taskMain

    $taskTip = Test-RejectedGit $taskRepo @('rev-parse','HEAD')
    [PushSmokeInput]::Key($taskMain,38)
    Wait-Rejected { (Read-RejectedLog).Contains("COMMIT_SELECTED index=217 id=$taskTip") }

    [void][PushSmokeInput]::SendMessageW($taskMain,0x10,[IntPtr]::Zero,[IntPtr]::Zero)
    if (-not $taskProcess.WaitForExit(5000) -or $taskProcess.ExitCode -ne 0) {
        throw 'The Log focus test did not close normally.'
    }
    [ordered]@{
        result = 'passed'
        fixture = $taskRepo
        rewritten_row = 217
        refreshed_row = 218
        up_moves_log_selection = $true
    } | ConvertTo-Json | Tee-Object -FilePath $taskResult
} catch {
    if ($taskProcess -and -not $taskProcess.HasExited) { Capture-Rejected 'failure.png' $taskMain }
    [ordered]@{ result = 'failed'; fixture = $taskRepo; error = $_.Exception.Message } | ConvertTo-Json | Set-Content -LiteralPath $taskResult
    throw
} finally { Stop-Rejected }
