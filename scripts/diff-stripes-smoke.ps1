$ErrorActionPreference = 'Stop'
$taskRoot = Split-Path -Parent $PSScriptRoot
$taskRepo = Join-Path $taskRoot ('.references/diff-stripes-' + [guid]::NewGuid().ToString('N'))
$taskData = $taskRepo + '-app-data'
$taskArtifacts = Join-Path $taskRoot 'artifacts/diff-stripes-smoke'
[IO.Directory]::CreateDirectory($taskRepo) | Out-Null
[IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')

function Write-FixtureText([switch] $WithChanges) {
    $text = foreach ($line in 1..180) {
        if ($WithChanges -and $line -eq 22) { 'inserted line' }
        if ($WithChanges -and $line -eq 90) { 'replacement' }
        elseif (!$WithChanges -or $line -ne 156) { "line $line" }
    }
    [IO.File]::WriteAllText((Join-Path $taskRepo 'example.txt'), ($text -join "`n") + "`n")
}

$null = Test-RejectedGit $taskRepo @('init', '--initial-branch=main')
$null = Test-RejectedGit $taskRepo @('config', 'user.name', 'Fixture')
$null = Test-RejectedGit $taskRepo @('config', 'user.email', 'fixture@example.invalid')
$null = Test-RejectedGit $taskRepo @('config', 'commit.gpgsign', 'false')
$null = Test-RejectedGit $taskRepo @('config', 'core.autocrlf', 'false')
Write-FixtureText
$null = Test-RejectedGit $taskRepo @('add', '.')
$null = Test-RejectedGit $taskRepo @('commit', '-m', 'Baseline')
Write-FixtureText -WithChanges
$null = Test-RejectedGit $taskRepo @('commit', '-am', 'Three changes')
$commit = Test-RejectedGit $taskRepo @('rev-parse', 'HEAD')
Write-FixtureText

try {
    Start-Rejected 'diff-stripes' -FileLog
    [PushSmokeInput]::Click($taskMain, 160, 160)
    Wait-Rejected { (Read-RejectedLog) -match 'EDITOR_DIFF_ACTION index=' }
    Capture-Rejected '01-working.png' $taskMain
    [PushSmokeInput]::Click($taskMain, 380, 64)
    Wait-Rejected { (Read-RejectedLog).Contains('EDITOR active=0') }
    Start-Sleep -Milliseconds 200
    [PushSmokeInput]::Click($taskMain, 610, 134)
    Wait-Rejected { (Read-RejectedLog) -match "STATE kind=Selection .*selected_id=$commit" }
    [PushSmokeInput]::Click($taskMain, 1300, 165)
    Wait-Rejected { (Read-RejectedLog).Contains('STATE kind=CommitPreview') }
    Capture-Rejected '02-history.png' $taskMain

    @'
from pathlib import Path
from PIL import Image
import sys

root = Path(sys.argv[1])
colors = [(68, 113, 82), (67, 105, 141), (101, 110, 118)]
for file, top, order in [
    ("01-working.png", 150, [2, 1, 0]),
    ("02-history.png", 150, [0, 1, 2]),
]:
    image = Image.open(root / file).convert("RGB")
    bands = [
        {y for y in range(top, image.height - 25)
         if any(image.getpixel((x, y)) == color
                for x in range(image.width - 55, image.width - 20))}
        for color in colors
    ]
    assert all(len(band) >= 2 for band in bands), (file, bands)
    assert max(bands[order[0]]) < min(bands[order[1]]), (file, bands)
    assert max(bands[order[1]]) < min(bands[order[2]]), (file, bands)
    print(file, [(min(band), max(band)) for band in bands])
'@ | python - $taskArtifacts
    if ($LASTEXITCODE -ne 0) { throw 'Could not verify the diff scrollbar stripes.' }
} catch {
    if ($taskProcess -and !$taskProcess.HasExited) { Capture-Rejected 'failure.png' $taskMain }
    throw
} finally { Stop-Rejected }
