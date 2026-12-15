$ErrorActionPreference = 'Stop'
if ($env:RUSTGIT_ISOLATED_DESKTOP -ne '1') {
    & (Join-Path $PSScriptRoot 'native-desktop.ps1') -TestScript $PSCommandPath -OutputPath 'artifacts/log-adjacent-native-isolated.log'
    if ($LASTEXITCODE -ne 0) { throw 'The isolated log navigation test failed. Read artifacts/log-adjacent-native-isolated.log.' }
    return
}
$taskRoot = Split-Path -Parent $PSScriptRoot
$taskRepo = Join-Path $taskRoot ('.references/log-adjacent-' + [guid]::NewGuid().ToString('N'))
$taskData = $taskRepo + '-app-data'
$taskArtifacts = Join-Path $taskRoot 'artifacts/log-adjacent-smoke'
[IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
$taskResult = Join-Path $taskArtifacts 'result.json'
[ordered]@{result='running'; fixture=$taskRepo} | ConvertTo-Json | Set-Content -LiteralPath $taskResult
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')
@'
from pathlib import Path
import subprocess
import sys

root = Path(sys.argv[1])
root.mkdir(parents=True)
def git(*args, **kwargs):
    return subprocess.run(["git", "-C", str(root), *args], check=True, capture_output=True, **kwargs).stdout.decode().strip()
git("init", "--initial-branch=master")
git("config", "core.autocrlf", "false")

history = bytearray()
def commit(ref, mark, subject, parent=None, merge=None):
    message = subject.encode()
    history.extend(f"commit refs/heads/{ref}\nmark :{mark}\ncommitter Fixture <fixture@example.invalid> {1740000000+mark} +0000\ndata {len(message)}\n".encode())
    history.extend(message + b"\n")
    if parent:
        history.extend(f"from :{parent}\n".encode())
    else:
        history.extend(b"M 100644 inline story.txt\ndata 5\nroot\n")
    if merge:
        history.extend(f"merge :{merge}\n".encode())
    history.extend(b"\n")
commit("master", 1, "Marked root")
commit("side", 2, "Marked side parent", 1)
for mark in range(3, 246):
    message = "Marked main ancestor" if mark == 100 else f"Main {mark}"
    commit("master", mark, message, 1 if mark == 3 else mark - 1)
commit("master", 246, "Marked merge", 245, 2)
history.extend(b"done\n")
git("fast-import", "--quiet", input=bytes(history))
git("reset", "--hard", "HEAD")
'@ | python - $taskRepo
if ($LASTEXITCODE -ne 0) { throw 'Cannot create the log navigation fixture.' }

$merge = Test-RejectedGit $taskRepo @('rev-parse','HEAD')
$side = Test-RejectedGit $taskRepo @('rev-parse','side')
$main = Test-RejectedGit $taskRepo @('rev-parse','HEAD^1')
$rootCommit = Test-RejectedGit $taskRepo @('rev-parse','side^')
$markedMain = Test-RejectedGit $taskRepo @('rev-list','--max-count=1','--grep=Marked main ancestor','HEAD')
$indexBefore = [Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index')))
function Selection-Count([string]$Commit) {
    [regex]::Matches((Read-RejectedLog), "COMMIT_SELECTED index=\d+ id=$Commit").Count
}
function Wait-Selection([string]$Commit, [int]$Before) {
    Wait-Rejected { (Selection-Count $Commit) -gt $Before }
    Start-Sleep -Milliseconds 140
}
function Open-Parents([string]$Commit) {
    $before = [regex]::Matches((Read-RejectedLog), "LOG_ADJACENT parent=true source=$Commit ").Count
    [PushSmokeInput]::Key($taskMain,39)
    Wait-Rejected { [regex]::Matches((Read-RejectedLog), "LOG_ADJACENT parent=true source=$Commit ").Count -gt $before }
    Start-Sleep -Milliseconds 140
}
try {
    Start-Rejected 'log-adjacent'
    if ((Read-RejectedLog) -notmatch 'STATE kind=Snapshot .*loaded=200 ') { throw 'The first log page already contains the distant parent.' }
    [PushSmokeInput]::Click($taskMain,620,135)
    Wait-Selection $merge 0
    Open-Parents $merge
    if ((Read-RejectedLog) -notmatch "LOG_ADJACENT parent=true source=$merge rows=\[1, 244\]") {
        throw 'The merge chooser omitted its distant parent.'
    }
    Capture-Rejected '01-choose-parent.png' $taskMain
    [PushSmokeInput]::Keys($taskMain,[int[]]@(27))
    if ([regex]::Matches((Read-RejectedLog),'COMMIT_SELECTED index=\d+ id=([0-9a-f]+)')[-1].Groups[1].Value -ne $merge) {
        throw 'Escape changed the log selection.'
    }
    Open-Parents $merge
    [PushSmokeInput]::Key($taskMain,50)
    Wait-Selection $side 0
    if ((Read-RejectedLog) -notmatch "COMMIT_SELECTED index=244 id=$side") {
        throw 'The distant parent did not open at its original row.'
    }
    Capture-Rejected '02-parent-on-later-page.png' $taskMain
    $before = Selection-Count $merge
    [PushSmokeInput]::Key($taskMain,37)
    Wait-Selection $merge $before
    Open-Parents $merge
    [PushSmokeInput]::Keys($taskMain,[int[]]@(36,13))
    Wait-Selection $main 0

    [PushSmokeInput]::Click($taskMain,470,104)
    Start-Sleep -Milliseconds 180
    [PushSmokeInput]::Type($taskMain,'Marked')
    Wait-Rejected {
        $filter = [regex]::Matches((Read-RejectedLog),'LOG_FILTER text="Marked" .*?commits=\[([^\]]*)\]')
        $filter.Count -gt 0 -and [regex]::Matches($filter[-1].Groups[1].Value,'[0-9a-f]{40}"').Count -eq 4
    }
    Capture-Rejected '03-filtered-graph.png' $taskMain
    $before = Selection-Count $merge
    [PushSmokeInput]::Click($taskMain,620,135)
    Wait-Selection $merge $before
    Open-Parents $merge
    if ((Read-RejectedLog) -notmatch "LOG_ADJACENT parent=true source=$merge rows=\[1, 2\]") {
        throw 'The filtered chooser omitted the visible dotted edge.'
    }
    Capture-Rejected '04-filtered-parent-chooser.png' $taskMain
    [PushSmokeInput]::Key($taskMain,13)
    Wait-Selection $markedMain 0
    [PushSmokeInput]::Click($taskMain,620,213)
    Wait-Selection $rootCommit 0
    $before = Selection-Count $side
    [PushSmokeInput]::Key($taskMain,37)
    Wait-Rejected { (Read-RejectedLog) -match "LOG_ADJACENT parent=false source=$rootCommit rows=\[1, 2\]" }
    Capture-Rejected '05-choose-child.png' $taskMain
    [PushSmokeInput]::Keys($taskMain,[int[]]@(40,13))
    Wait-Selection $side $before

    if ((Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $merge -or
        [Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index'))) -ne $indexBefore) {
        throw 'Log navigation changed the checkout.'
    }
    [ordered]@{result='passed'; fixture=$taskRepo; choose_parent=$true; choose_child=$true; cancel=$true;
        distant_row=244; numbered_selection=$true; projected_edges=$true; head_index_preserved=$true} |
        ConvertTo-Json | Tee-Object -FilePath $taskResult
} catch {
    if ($taskProcess -and -not $taskProcess.HasExited) { Capture-Rejected 'failure.png' $taskMain }
    [ordered]@{result='failed'; fixture=$taskRepo; error=$_.Exception.Message} | ConvertTo-Json | Set-Content -LiteralPath $taskResult
    throw
} finally {
    Stop-Rejected
}
