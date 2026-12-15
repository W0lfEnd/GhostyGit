$ErrorActionPreference = 'Stop'
$taskRoot = Split-Path -Parent $PSScriptRoot
$taskFixture = Join-Path $taskRoot ('.references\conflict-smoke-' + [guid]::NewGuid().ToString('N'))
$taskArtifacts = Join-Path $taskRoot 'artifacts\conflict-smoke'
[System.IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
$taskResult = Join-Path $taskArtifacts 'result.json'
[ordered]@{ result='running'; fixture=$taskFixture } | ConvertTo-Json | Set-Content -LiteralPath $taskResult
$taskRepo = & python (Join-Path $PSScriptRoot 'create-conflict-fixture.py') $taskFixture
if ($LASTEXITCODE -ne 0) { throw 'Cannot create the isolated conflict fixture.' }
$taskData = Join-Path $taskFixture 'data'
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')
function Conflict-Title([string] $Name) { return "Merge Revisions for $(Join-Path $taskRepo $Name)" }
function Open-ConflictFile([int] $Row, [string] $Name) {
    [PushSmokeInput]::Click($taskConflicts,140,(91+26*$Row))
    [PushSmokeInput]::Click($taskConflicts,690,134)
    Wait-Rejected { (Find-Rejected (Conflict-Title $Name)) -ne [IntPtr]::Zero }
    $script:taskEditor=Find-Rejected (Conflict-Title $Name)
    if ([PushSmokeInput]::IsWindowEnabled($taskConflicts)) { throw 'The merge editor did not disable its owner.' }
    if ([PushSmokeInput]::GetWindow($taskEditor,4) -ne $taskConflicts) { throw 'The merge editor has the wrong native owner.' }
    Capture-Rejected "$Name-open.png" $taskEditor
}
function Focus-Result {
    [PushSmokeInput]::Click($taskEditor,620,160)
    Start-Sleep -Milliseconds 150
}
function Set-MergeText([string] $Text) {
    Focus-Result
    [PushSmokeInput]::Key($taskEditor,65,$false,$true)
    $taskLines=$Text.Split("`n")
    for ($taskIndex=0; $taskIndex -lt $taskLines.Length; $taskIndex++) {
        if ($taskIndex -gt 0) { [PushSmokeInput]::Key($taskEditor,13) }
        [PushSmokeInput]::Type($taskEditor,$taskLines[$taskIndex])
    }
}
try {
    Start-Rejected 'conflicts'
    [PushSmokeInput]::Click($taskMain,1480,903)
    Wait-Rejected { (Find-Rejected 'Conflicts') -ne [IntPtr]::Zero }
    $taskConflicts=Find-Rejected 'Conflicts'
    Wait-Rejected { (Read-RejectedLog).Contains('CONFLICT files=') }
    Capture-Rejected '01-conflict-list.png' $taskConflicts
    if ([PushSmokeInput]::IsWindowEnabled($taskMain)) { throw 'Conflicts did not disable the main window.' }
    $taskOriginal=Test-RejectedGit $taskRepo @('ls-files','--unmerged')
    $taskOriginalFile=[System.IO.File]::ReadAllText((Join-Path $taskRepo 'edit.txt'))
    Open-ConflictFile 1 'edit.txt'
    [PushSmokeInput]::Key($taskEditor,27)
    Wait-Rejected { (Find-Rejected (Conflict-Title 'edit.txt')) -eq [IntPtr]::Zero }
    if ((Test-RejectedGit $taskRepo @('ls-files','--unmerged')) -ne $taskOriginal -or [System.IO.File]::ReadAllText((Join-Path $taskRepo 'edit.txt')) -ne $taskOriginalFile) { throw 'Cancelling the untouched merge changed files or index.' }
    Open-ConflictFile 1 'edit.txt'
    Set-MergeText "обидві зміни`nmanual result"
    [PushSmokeInput]::Key($taskEditor,27)
    Capture-Rejected '02-discard-prompt.png' $taskEditor
    [PushSmokeInput]::Key($taskEditor,27)
    Start-Sleep -Milliseconds 150
    # Accepting a whole side is one undo step and does not save to disk.
    [PushSmokeInput]::Click($taskEditor,65,21)
    Focus-Result
    [PushSmokeInput]::Key($taskEditor,90,$false,$true)
    [PushSmokeInput]::Key($taskEditor,90,$true,$true)
    [PushSmokeInput]::Key($taskEditor,90,$false,$true)
    Capture-Rejected '03-edited-result.png' $taskEditor
    [PushSmokeInput]::Key($taskEditor,13,$false,$true)
    Wait-Rejected { (Find-Rejected (Conflict-Title 'edit.txt')) -eq [IntPtr]::Zero }
    $taskExpected="обидві зміни`nmanual result"
    if ([System.IO.File]::ReadAllText((Join-Path $taskRepo 'edit.txt')) -ne $taskExpected) { throw 'The manual merge result changed during native input or undo.' }
    if ((Test-RejectedGit $taskRepo @('show',':edit.txt')) -ne $taskExpected) { throw 'The manual result was not staged.' }
    Capture-Rejected '04-file-resolved.png' $taskConflicts
    # The first remaining row is the literal Unicode/glob name.
    [PushSmokeInput]::Click($taskConflicts,130,91)
    [PushSmokeInput]::Click($taskConflicts,690,62)
    Wait-Rejected { -not (Test-RejectedGit $taskRepo @('ls-files','--unmerged','--','[ї].txt')) }
    if ((Test-RejectedGit $taskRepo @('show',':[ї].txt')) -ne 'main') { throw 'Accept Yours selected the wrong Git stage.' }
    Capture-Rejected '05-yours-resolved.png' $taskConflicts
    [PushSmokeInput]::Click($taskConflicts,130,91)
    [PushSmokeInput]::Click($taskConflicts,690,98)
    Wait-Rejected { -not (Test-RejectedGit $taskRepo @('ls-files','--unmerged','--','other.txt')) }
    if ((Test-RejectedGit $taskRepo @('show',':other.txt')) -ne 'feature') { throw 'Accept Theirs selected the wrong Git stage.' }
    Capture-Rejected '06-theirs-resolved.png' $taskConflicts
    Open-ConflictFile 0 'zlarge.txt'
    $taskProcess.Refresh()
    $taskLargeWorking=[Math]::Round($taskProcess.WorkingSet64/1MB,2)
    $taskLargePrivate=[Math]::Round($taskProcess.PrivateMemorySize64/1MB,2)
    # Whole-side acceptance loads more than 40,000 lines. Ctrl+End must reveal the last row.
    [PushSmokeInput]::Click($taskEditor,65,21)
    Focus-Result
    [PushSmokeInput]::Key($taskEditor,35,$false,$true)
    Start-Sleep -Milliseconds 200
    [PushSmokeInput]::Type($taskEditor,'tail after line 40000')
    Capture-Rejected '07-large-bottom.png' $taskEditor
    Wait-Rejected { (Read-RejectedLog) -match 'EDITOR rows=4000[12] shaped=\d+ first_row=399\d+' }
    $taskShaped=[regex]::Matches((Read-RejectedLog),'EDITOR rows=(\d+) shaped=(\d+) first_row=(\d+)')
    if (-not $taskShaped.Count -or @($taskShaped | Where-Object { [int]$_.Groups[2].Value -gt 50 }).Count) { throw 'The editor shaped more than its visible rows.' }
    [PushSmokeInput]::Key($taskEditor,13,$false,$true)
    Wait-Rejected { (Find-Rejected (Conflict-Title 'zlarge.txt')) -eq [IntPtr]::Zero }
    if (Test-RejectedGit $taskRepo @('ls-files','--unmerged')) { throw 'Unmerged files remain.' }
    $taskLarge=[System.IO.File]::ReadAllText((Join-Path $taskRepo 'zlarge.txt'))
    if (-not $taskLarge.StartsWith("main first line`n") -or -not $taskLarge.EndsWith("unchanged text row 39999 content`ntail after line 40000")) { throw 'Large-file navigation or input changed the wrong text.' }
    if ((Test-RejectedGit $taskRepo @('show',':unrelated.txt')) -ne 'staged' -or [System.IO.File]::ReadAllText((Join-Path $taskRepo 'unrelated.txt')) -ne "working`n") { throw 'Resolving conflicts changed an unrelated staged or working file.' }
    if ([System.IO.File]::ReadAllText((Join-Path $taskRepo 'untracked.txt')) -ne "keep`n") { throw 'Resolving conflicts changed an untracked file.' }
    if (-not (Test-Path -LiteralPath (Join-Path $taskRepo '.git\MERGE_HEAD'))) { throw 'Resolving files continued the Git operation automatically.' }
    Capture-Rejected '08-all-resolved.png' $taskConflicts
    [PushSmokeInput]::Key($taskConflicts,27)
    Wait-Rejected { (Find-Rejected 'Conflicts') -eq [IntPtr]::Zero }
    if (-not [PushSmokeInput]::IsWindowEnabled($taskMain)) { throw 'The main window was not enabled after resolving conflicts.' }
    Capture-Rejected '09-main-resolved.png' $taskMain
    [ordered]@{ result='passed'; fixture=$taskFixture; untouched_cancel=$true; edited_cancel_prompt=$true; unicode_manual_result=$true; undo_redo=$true; accept_yours=$true; accept_theirs=$true; large_file_rows=40001; large_editor_working_mib=$taskLargeWorking; large_editor_private_mib=$taskLargePrivate; unrelated_staged_and_working_preserved=$true; no_automatic_continue=$true } | ConvertTo-Json | Set-Content -LiteralPath $taskResult
    Get-Content -LiteralPath $taskResult
} catch {
    [ordered]@{ result='failed'; fixture=$taskFixture; error=$_.Exception.Message } | ConvertTo-Json | Set-Content -LiteralPath $taskResult
    throw
} finally { Stop-Rejected }
