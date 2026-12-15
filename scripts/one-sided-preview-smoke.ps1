$ErrorActionPreference='Stop'
if ($env:RUSTGIT_ISOLATED_DESKTOP -ne '1') {
    & (Join-Path $PSScriptRoot 'native-desktop.ps1') -TestScript $PSCommandPath -OutputPath 'artifacts/one-sided-preview-native.log'
    exit $LASTEXITCODE
}

$taskRoot=Split-Path -Parent $PSScriptRoot
$taskRepo=Join-Path $taskRoot ('.references/one-sided-ghostygit-'+[guid]::NewGuid().ToString('N'))
$taskData=$taskRepo+'-app-data'
$taskArtifacts=Join-Path $taskRoot 'artifacts/one-sided-preview-smoke'
$taskReport=Join-Path $taskArtifacts 'result.json'
[IO.Directory]::CreateDirectory($taskArtifacts)|Out-Null
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')

@'
from pathlib import Path
from PIL import Image
import subprocess, sys

root = Path(sys.argv[1])
root.mkdir()
def git(*args):
    subprocess.run(
        ['git', '-C', str(root), '-c', 'user.name=Fixture', '-c', 'user.email=fixture@example.invalid',
         '-c', 'commit.gpgsign=false', '-c', 'core.autocrlf=false', *args],
        check=True, capture_output=True,
    )
def image(name, color):
    Image.new('RGB', (180, 120), color).save(root / name)

git('init', '--initial-branch=main')
image('a-delete.png', (204, 51, 100))
(root / 'b-delete.txt').write_bytes(b'deleted file\nsecond line\n')
git('add', '.')
git('commit', '-m', 'Baseline')
(root / 'a-delete.png').unlink()
git('rm', 'b-delete.txt')
image('c-add.png', (33, 140, 215))
(root / 'd-add.txt').write_bytes(b'added file\nsecond line\n')
git('add', 'c-add.png', 'd-add.txt')
(root / 'discarded.txt').write_bytes(b'transient\n')
git('add', 'discarded.txt')
(root / 'discarded.txt').unlink()
image('e-untracked.png', (204, 120, 55))
'@ | python - $taskRepo
if ($LASTEXITCODE -ne 0) { throw 'Cannot create the one-sided preview fixture.' }

function Select-Change([int]$Y,[string]$Expected,[string]$Name) {
    $before=[regex]::Matches((Read-RejectedLog),[regex]::Escape($Expected)).Count
    [PushSmokeInput]::Click($taskMain,160,$Y)
    Wait-Rejected { [regex]::Matches((Read-RejectedLog),[regex]::Escape($Expected)).Count -gt $before }
    Capture-Rejected $Name $taskMain
}

try {
    Start-Rejected 'one-sided' -FileLog
    $order='EDITOR active=18446744073709551614 order=[0, 18446744073709551614]'
    Wait-Rejected { (Read-RejectedLog).Contains('changes=["a-delete.png", "b-delete.txt", "c-add.png", "d-add.txt", "e-untracked.png"]') }
    Select-Change 160 'IMAGE_PREVIEW sides=1 decoded=1 change=Some(Removed)' '01-deleted-image.png'
    Select-Change 184 '-deleted file' '02-deleted-text.png'
    Select-Change 208 'IMAGE_PREVIEW sides=1 decoded=1 change=Some(Added)' '03-added-image.png'
    Select-Change 232 '+added file' '04-added-text.png'
    [PushSmokeInput]::Click($taskMain,62,256)
    Capture-Rejected '05-untracked-expanded.png' $taskMain
    Select-Change 280 'IMAGE_PREVIEW sides=1 decoded=1 change=Some(Added)' '05-untracked-image.png'
    if ([regex]::Matches((Read-RejectedLog),[regex]::Escape($order)).Count -ne 5) {
        throw 'Opening changes did not reuse the same preview tab.'
    }

    [PushSmokeInput]::Click($taskMain,160,232)
    [PushSmokeInput]::Key($taskMain,115)
    Wait-Rejected { (Read-RejectedLog).Contains('EDITOR active=1 order=[0, 18446744073709551614, 1]') }
    Select-Change 160 'IMAGE_PREVIEW sides=1 decoded=1 change=Some(Removed)' '06-returns-to-preview.png'
    Wait-Rejected { (Read-RejectedLog).Contains('EDITOR active=18446744073709551614 order=[0, 18446744073709551614, 1]') }
    [PushSmokeInput]::Key($taskMain,27)
    Wait-Rejected { (Read-RejectedLog).Contains('EDITOR closed id=18446744073709551614 order=[0, 1]') }

    @'
from collections import Counter
from pathlib import Path
from PIL import Image
import sys

root = Path(sys.argv[1])
def screenshot(name):
    return Image.open(root / name).convert('RGB')

for name, color in [
    ('01-deleted-image.png', (204, 51, 100)),
    ('03-added-image.png', (33, 140, 215)),
    ('05-untracked-image.png', (204, 120, 55)),
]:
    image = screenshot(name)
    # The photo's original pixels span the center of the whole preview.
    colors = Counter(image.crop((835, 330, 1055, 680)).get_flattened_data())
    assert colors[color] == 180 * 120, (name, colors[color])
    assert Counter(image.crop((365, 85, 1525, 113)).get_flattened_data())[(35, 53, 88)] > 20000, name

for name, color in [('02-deleted-text.png', (72, 74, 74)), ('04-added-text.png', (41, 68, 54))]:
    image = screenshot(name)
    widths = [
        sum(image.getpixel((x, y)) == color for x in range(430, 1520))
        for y in range(145, 195)
    ]
    assert max(widths) > 1000, (name, max(widths))

for name, y, color in [('01-deleted-image.png', 160, (111, 115, 122)), ('03-added-image.png', 208, (115, 189, 121))]:
    image = screenshot(name)
    pixels = Counter(image.crop((138, y-9, 217, y+8)).get_flattened_data())
    assert pixels[color] > 3, (name, pixels[color])
'@ | python - $taskArtifacts
    if ($LASTEXITCODE -ne 0) { throw 'The one-sided preview screenshots did not match the reference states.' }

    [ordered]@{result='passed';fixture=$taskRepo;removed_image=$true;added_image=$true;untracked_image=$true;single_text_panes=$true;file_status_colors=$true;working_tab_reused=$true;project_file_tab_separate=$true} |
        ConvertTo-Json | Tee-Object -FilePath $taskReport
} catch {
    [ordered]@{result='failed';fixture=$taskRepo;error=$_.Exception.Message} | ConvertTo-Json | Set-Content -LiteralPath $taskReport
    throw
} finally { Stop-Rejected }
