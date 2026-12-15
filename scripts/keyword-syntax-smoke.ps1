$ErrorActionPreference = 'Stop'
$taskRoot = Split-Path -Parent $PSScriptRoot
$taskRepo = Join-Path $taskRoot ('.references/keyword-syntax-' + [guid]::NewGuid().ToString('N'))
$taskData = $taskRepo + '-app-data'
$taskArtifacts = Join-Path $taskRoot 'artifacts/keyword-syntax-smoke'
[IO.Directory]::CreateDirectory($taskRepo) | Out-Null
[IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')

function Write-Code([string] $Name) {
    $source = @"
public class $Name {
    void Print() {
        // return if var
        System.Console.WriteLine("return if var");
    }
}
"@
    [IO.File]::WriteAllText((Join-Path $taskRepo 'example.CS'), $source)
    $function = $Name.ToLowerInvariant()
    $rust = @"
pub fn $function() {
    let number = 42;
    // return if var
    println!("return if var");
}
"@
    [IO.File]::WriteAllText((Join-Path $taskRepo 'zed.rs'), $rust)
}

$null = Test-RejectedGit $taskRepo @('init', '--initial-branch=main')
$null = Test-RejectedGit $taskRepo @('config', 'user.name', 'Fixture')
$null = Test-RejectedGit $taskRepo @('config', 'user.email', 'fixture@example.invalid')
$null = Test-RejectedGit $taskRepo @('config', 'commit.gpgsign', 'false')
$null = Test-RejectedGit $taskRepo @('config', 'core.autocrlf', 'false')
Write-Code 'Baseline'
$null = Test-RejectedGit $taskRepo @('add', '.')
$null = Test-RejectedGit $taskRepo @('commit', '-m', 'Baseline')
Write-Code 'Revision'
$null = Test-RejectedGit $taskRepo @('commit', '-am', 'Rename class')
$commit = Test-RejectedGit $taskRepo @('rev-parse', 'HEAD')
Write-Code 'Working'

try {
    Start-Rejected 'keyword-syntax' -FileLog
    [PushSmokeInput]::Click($taskMain, 160, 160)
    Wait-Rejected { (Read-RejectedLog) -match 'EDITOR_DIFF_ACTION index=0' }
    Capture-Rejected '01-working-diff.png' $taskMain
    [PushSmokeInput]::Click($taskMain, 160, 160)
    [PushSmokeInput]::Key($taskMain, 115)
    Wait-Rejected { (Read-RejectedLog) -match 'EDITOR active=1 ' }
    Capture-Rejected '02-file-editor.png' $taskMain
    [PushSmokeInput]::Click($taskMain, 160, 184)
    Wait-Rejected { (Read-RejectedLog) -match 'PREVIEW patch=.*pub fn working' }
    Capture-Rejected '03-rust-diff.png' $taskMain
    [PushSmokeInput]::Key($taskMain, 115)
    Wait-Rejected { (Read-RejectedLog) -match 'EDITOR active=2 ' }
    Capture-Rejected '04-rust-editor.png' $taskMain
    [PushSmokeInput]::Click($taskMain, 380, 64)
    Wait-Rejected { (Read-RejectedLog).Contains('EDITOR active=0') }
    Start-Sleep -Milliseconds 250
    [PushSmokeInput]::Click($taskMain, 610, 134)
    Wait-Rejected { (Read-RejectedLog) -match "STATE kind=Selection .*selected_id=$commit" }
    Start-Sleep -Milliseconds 250
    [PushSmokeInput]::Click($taskMain, 1300, 165)
    Wait-Rejected { (Read-RejectedLog).Contains('STATE kind=CommitPreview') }
    Capture-Rejected '05-history-diff.png' $taskMain

    @'
from pathlib import Path
from PIL import Image
import sys

root = Path(sys.argv[1])
def styled_count(image, x0, y0, x1, y1):
    pixels = image.crop((x0, y0, x1, y1)).get_flattened_data()
    return sum(abs(r - 207) <= 10 and abs(g - 142) <= 10 and abs(b - 109) <= 10
               for r, g, b in pixels)

for file, top, sides in [
    ("01-working-diff.png", 150, [(355, 880), (992, 1535)]),
    ("02-file-editor.png", 86, [(360, 1535)]),
    ("03-rust-diff.png", 150, [(355, 880), (992, 1535)]),
    ("04-rust-editor.png", 86, [(360, 1535)]),
    ("05-history-diff.png", 150, [(355, 880), (970, 1535)]),
]:
    image = Image.open(root / file).convert("RGB")
    for left, right in sides:
        assert styled_count(image, left, top, right, top + 22) > 30, (file, left)
        assert styled_count(image, left, top + 44, right, top + 88) == 0, (file, left)
    print(f"{file}: keyword color appears only in code")
'@ | python - $taskArtifacts
    if ($LASTEXITCODE -ne 0) { throw 'Keyword highlighting did not match the native preview.' }
} catch {
    if ($taskProcess -and !$taskProcess.HasExited) { Capture-Rejected 'failure.png' $taskMain }
    throw
} finally { Stop-Rejected }
