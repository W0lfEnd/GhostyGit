$ErrorActionPreference = 'Stop'
$taskRoot = Split-Path -Parent $PSScriptRoot
$taskFixture = Join-Path $taskRoot ('.references/image-surfaces-' + [guid]::NewGuid().ToString('N'))
$taskArtifacts = Join-Path $taskRoot 'artifacts/image-surfaces-smoke'
[IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
$fixture = (& python (Join-Path $PSScriptRoot 'create-menu-fixture.py') $taskFixture --all-refs) | ConvertFrom-Json
if ($LASTEXITCODE -ne 0) { throw 'Cannot create the image preview fixture.' }
$taskRepo = $fixture.repo
$taskData = $fixture.data
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')

@'
from pathlib import Path
from PIL import Image
import subprocess
import sys

root = Path(sys.argv[1])
def git(*args):
    subprocess.run(["git", "-C", str(root), *args], check=True, capture_output=True)
def write(color):
    Image.new("RGB", (180, 120), color).save(root / "a-picture.png")

git("restore", "--worktree", "--", "src/main.rs")
write((200, 45, 83))
Image.new("RGB", (180, 120), (175, 44, 193)).save(root / "b-worktree-only.png")
git("add", "a-picture.png", "b-worktree-only.png")
git("commit", "-m", "Add picture")
write((35, 118, 215))
git("commit", "-am", "Replace picture")
git("switch", "-c", "image-preview")
write((30, 167, 109))
git("rm", "b-worktree-only.png")
for number in range(100):
    (root / f"preview-{number:03d}.txt").write_text("branch-side file\n")
git("add", ".")
git("commit", "-m", "Comparison images and files")
git("switch", "main")
write((220, 174, 23))
git("stash", "push", "-m", "Snapshot preview")
write((217, 90, 30))
'@ | python - $taskRepo
if ($LASTEXITCODE -ne 0) { throw 'Cannot populate the image preview fixture.' }

function Hits([string] $Pattern) {
    return [regex]::Matches((Read-RejectedLog), $Pattern).Count
}

try {
    Start-Rejected 'image-surfaces' -FileLog
    [PushSmokeInput]::Click($taskMain, 610, 212)
    $head = Test-RejectedGit $taskRepo @('rev-parse', 'HEAD')
    Wait-Rejected { (Read-RejectedLog) -match "STATE kind=Selection .*selected_id=$head" }
    Start-Sleep -Milliseconds 250
    [PushSmokeInput]::Click($taskMain, 1300, 165)
    Wait-Rejected { (Hits 'IMAGE_PREVIEW sides=2 decoded=2') -ge 1 }
    Capture-Rejected '01-commit-image.png' $taskMain

    [PushSmokeInput]::Click($taskMain, 355, 20)
    Start-Sleep -Milliseconds 200
    [PushSmokeInput]::Key($taskMain, 65, $false, $true)
    [PushSmokeInput]::Type($taskMain, 'image-preview')
    Start-Sleep -Milliseconds 200
    [PushSmokeInput]::Keys($taskMain, [int[]]@(36, 13))
    Wait-Rejected { (Hits 'BRANCH_ACTIONS_READY index=\d+ focused=true') -ge 1 }
    [PushSmokeInput]::Keys($taskMain, [int[]]@(36, 40, 40, 40, 13))
    Wait-Rejected { (Hits 'IMAGE_PREVIEW sides=2 decoded=2') -ge 2 }
    Capture-Rejected '02-worktree-image.png' $taskMain

    [PushSmokeInput]::Drag($taskMain, 337, 216, 337, 809)
    Capture-Rejected '03-dragged-to-end.png' $taskMain
    [PushSmokeInput]::Wheel($taskMain, 170, 420, 7200)

    [PushSmokeInput]::Click($taskMain, 120, 155)
    Wait-Rejected { (Hits 'IMAGE_PREVIEW sides=2 decoded=2') -ge 3 }
    Capture-Rejected '04-swapped-worktree-image.png' $taskMain

    [PushSmokeInput]::Click($taskMain, 160, 244)
    Wait-Rejected { (Hits 'IMAGE_PREVIEW sides=1 decoded=1 change=Some\(Added\)') -ge 1 }
    Capture-Rejected '04b-worktree-only-image.png' $taskMain

    [PushSmokeInput]::Click($taskMain, 380, 64)
    Wait-Rejected { (Hits 'EDITOR active=0 ') -ge 1 }
    Capture-Rejected '05-inactive-comparison-tab.png' $taskMain
    $close = @'
from pathlib import Path
from PIL import Image
import sys
image = Image.open(Path(sys.argv[1]) / "04b-worktree-only-image.png").convert("RGB")
right = max(x for x in range(400, 1150) if image.getpixel((x, 56)) == (35, 53, 88))
print(right - 16, 64)
'@ | python - $taskArtifacts
    if ($LASTEXITCODE -ne 0) { throw 'The Changes tab bounds are unavailable.' }
    $x, $y = $close.Split(' ')
    [PushSmokeInput]::Click($taskMain, [int]$x, [int]$y)
    Wait-Rejected { (Hits 'COMPARISON_EDITOR closed') -ge 1 }
    if ((Read-RejectedLog).Contains('COMPARISON_CLOSED')) { throw 'The tab close also closed the file tree.' }

    [PushSmokeInput]::Click($taskMain, 318, 64)
    Wait-Rejected { (Read-RejectedLog).Contains('COMPARISON_CLOSED') }
    Start-Sleep -Milliseconds 250
    [PushSmokeInput]::Click($taskMain, 212, 64)
    Start-Sleep -Milliseconds 250
    [PushSmokeInput]::Click($taskMain, 140, 141)
    Wait-Rejected { (Hits 'STASH selected=') -ge 1 }
    [PushSmokeInput]::Key($taskMain, 13)
    Wait-Rejected { (Hits 'IMAGE_PREVIEW sides=2 decoded=2') -ge 4 }
    Capture-Rejected '06-stash-image.png' $taskMain

    [PushSmokeInput]::Click($taskMain, 380, 64)
    Start-Sleep -Milliseconds 250
    [PushSmokeInput]::RightClick($taskMain, 620, 212)
    Wait-Rejected { (Hits 'COMMIT_MENU opened') -ge 1 }
    Start-Sleep -Milliseconds 200
    $origin = [regex]::Matches((Read-RejectedLog), 'COMMIT_MENU opened index=\d+ id=[a-f0-9]+ x=([\d.]+) y=([\d.]+)')[-1]
    [PushSmokeInput]::Click($taskMain, ([int][double]$origin.Groups[1].Value + 65), ([int][double]$origin.Groups[2].Value + 122))
    Wait-Rejected { (Read-RejectedLog).Contains("REVISION tree commit=$head path=") }
    Start-Sleep -Milliseconds 250
    [PushSmokeInput]::Keys($taskMain, [int[]]@(36, 40, 40, 40, 13))
    Wait-Rejected { (Hits 'IMAGE_PREVIEW sides=1 decoded=1 change=None') -ge 1 }
    Capture-Rejected '07-historical-image.png' $taskMain
    [PushSmokeInput]::Click($taskMain, 140, 198)
    [PushSmokeInput]::Key($taskMain, 68, $false, $true)
    Wait-Rejected { (Hits 'IMAGE_PREVIEW sides=2 decoded=2') -ge 5 }
    Capture-Rejected '08-revision-compare-local-image.png' $taskMain

    @'
from collections import Counter
from pathlib import Path
from PIL import Image
import sys

root = Path(sys.argv[1])
def open_image(name):
    return Image.open(root / name).convert("RGB")
def panes(name, left, right):
    image = open_image(name)
    for bounds, color in [((370, 160, 940, 870), left), ((950, 160, 1530, 870), right)]:
        assert Counter(image.crop(bounds).get_flattened_data())[color] > 10000, (name, color)

panes("01-commit-image.png", (200, 45, 83), (35, 118, 215))
panes("02-worktree-image.png", (217, 90, 30), (30, 167, 109))
panes("04-swapped-worktree-image.png", (30, 167, 109), (217, 90, 30))
panes("06-stash-image.png", (35, 118, 215), (220, 174, 23))
assert Counter(open_image("07-historical-image.png").get_flattened_data())[(35, 118, 215)] > 10000
panes("08-revision-compare-local-image.png", (35, 118, 215), (217, 90, 30))
assert Counter(open_image("04b-worktree-only-image.png").get_flattened_data())[(175, 44, 193)] == 180 * 120
def thumb(name):
    image = open_image(name)
    gray = {(85, 86, 91), (113, 115, 122)}
    return [y for y in range(208, 865) if image.getpixel((337, y)) in gray]
top = thumb("02-worktree-image.png")
bottom = thumb("03-dragged-to-end.png")
assert len(top) >= 18 and len(bottom) >= 18 and min(bottom) > min(top) + 400, (top, bottom)
'@ | python - $taskArtifacts
    if ($LASTEXITCODE -ne 0) { throw 'An image pane or the comparison scrollbar did not render correctly.' }
    'Image comparisons, the draggable file tree scrollbar and the inactive tab close passed.'
} catch {
    if ($taskProcess -and !$taskProcess.HasExited) { Capture-Rejected 'failure.png' $taskMain }
    throw
} finally { Stop-Rejected }
