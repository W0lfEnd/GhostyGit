$ErrorActionPreference='Stop'
if($env:RUSTGIT_ISOLATED_DESKTOP -ne '1'){
    & (Join-Path $PSScriptRoot 'native-desktop.ps1') -TestScript $PSCommandPath -OutputPath 'artifacts/commit-preview-native.log'
    if($LASTEXITCODE -ne 0){throw 'The isolated preview test failed. Read artifacts/commit-preview-native.log.'}
    return
}

$taskRoot=Split-Path -Parent $PSScriptRoot
$taskRepo=Join-Path $taskRoot ('.references/commit-preview-'+[guid]::NewGuid().ToString('N'))
$taskData=$taskRepo+'-app-data'
$taskArtifacts=Join-Path $taskRoot 'artifacts/commit-preview-smoke'
[IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
[IO.Directory]::CreateDirectory($taskData) | Out-Null
$report=Join-Path $taskArtifacts 'result.json'
$fixture=Join-Path $PSScriptRoot 'create-fixture.py'
& python $fixture $taskRepo
if($LASTEXITCODE -ne 0){throw 'Cannot create the preview fixture.'}
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')

$asset=Join-Path $taskRepo 'a-settings.asset'
$original=@'
atlasWidth: 0
atlasHeight: 0
characterSequence:
referencedFontAssetGUID:
referencedTextAssetGUID:
fontStyle: 0
'@
$original=$original.Replace("`r`n","`n")+"`n"
[IO.File]::WriteAllText($asset,$original)
$null=Test-RejectedGit $taskRepo @('add','a-settings.asset')
$null=Test-RejectedGit $taskRepo @('commit','-m','Initial asset')
$changed=$original.Replace(":`n",": `n")
[IO.File]::WriteAllText($asset,$changed)
for($i=0;$i -lt 60;$i++){
    [IO.File]::WriteAllText((Join-Path $taskRepo ('z-{0:D2}.txt' -f $i)),"item $i")
}
$null=Test-RejectedGit $taskRepo @('add','a-settings.asset','z-*.txt')
$null=Test-RejectedGit $taskRepo @('commit','-m','Whitespace and many files')
$commit=Test-RejectedGit $taskRepo @('rev-parse','HEAD')
$null=Test-RejectedGit $taskRepo @('commit','--allow-empty','-m','No changes')
$emptyCommit=Test-RejectedGit $taskRepo @('rev-parse','HEAD')
$markdown=@'
# Український заголовок

Звичайний текст із **жирним**, *курсивом* та `кодом`. [До другого розділу](#second-section)

| Стан | Опис |
| --- | --- |
| Готово | [Посилання](src/main.rs) |

- [x] Готовий пункт
- Наступний пункт

> Цитата з документа.

```text
console example
```

![Raster sample](media%20sample.png)

![Vector sample](/media.svg?v=2)

![Missing sample](missing.png)

'@
$markdown += ([string][char]10+[char]10+'Filler paragraph.')*36
$markdown += [string][char]10+[char]10+'## Second section'+[char]10
$markdown += [string][char]10+'[Відкрити посібник](guide%20notes.md#%D0%B2%D1%81%D1%82%D1%83%D0%BF-1)'+[char]10
$markdown += ([string][char]10+[char]10+'More context after the heading.')*36
$markdown += [string][char]10+[char]10+'![Late image](late.svg)'+[char]10
$readme=Join-Path $taskRepo 'README.md'
[IO.File]::WriteAllText($readme,$markdown)
$guide=('# Guide notes'+[char]10) + (([string][char]10+[char]10+'Before the selected heading.')*50)
$guide += [string][char]10+[char]10+'## Вступ {#вступ-1}'+[char]10+'The selected section.'+[char]10
[IO.File]::WriteAllText((Join-Path $taskRepo 'guide notes.md'),$guide)
$testSvg='<svg xmlns="http://www.w3.org/2000/svg" width="140" height="65"><rect width="140" height="65" fill="#ed8420"/></svg>'
[IO.File]::WriteAllText((Join-Path $taskRepo 'media.svg'),$testSvg)
[IO.File]::WriteAllText((Join-Path $taskRepo 'late.svg'),$testSvg)
@'
from PIL import Image
import sys
Image.new("RGB", (132, 72), (17, 151, 203)).save(sys.argv[1])
'@ | python - (Join-Path $taskRepo 'media sample.png')
if($LASTEXITCODE -ne 0){throw 'Cannot create the local image fixture.'}

function Click-MarkdownLink([int]$X,[int]$Y){
    [PushSmokeInput]::Move($taskMain,$X,$Y)
    $position=[IntPtr]($X+($Y -shl 16))
    [void][PushSmokeInput]::SendMessageW($taskMain,0x201,[IntPtr]1,$position)
    # InteractiveText installs its release listener on the frame after pointer-down.
    Start-Sleep -Milliseconds 140
    [void][PushSmokeInput]::SendMessageW($taskMain,0x202,[IntPtr]::Zero,$position)
}

# Delay only the file-list read in this fixture. The production binary uses ordinary Git.
$shim=Join-Path $taskData 'bin'
[IO.Directory]::CreateDirectory($shim)|Out-Null
$env:RUSTGIT_TEST_REAL_GIT=(Get-Command git.exe).Source
$env:RUSTGIT_TEST_FILE_GATE=Join-Path $taskData 'files.gate'
$env:RUSTGIT_TEST_FILE_STARTED=Join-Path $taskData 'files.started'
$shimSource=Join-Path $shim 'git.rs'
@'
use std::{env, fs, path::PathBuf, process::Command, thread, time::{Duration, Instant}};
fn main() {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let gate = PathBuf::from(env::var_os("RUSTGIT_TEST_FILE_GATE").unwrap());
    if gate.is_file() && args.iter().any(|arg| arg == "diff-tree")
        && args.iter().any(|arg| arg == "--name-only")
    {
        fs::write(env::var_os("RUSTGIT_TEST_FILE_STARTED").unwrap(), b"started").unwrap();
        let started = Instant::now();
        while gate.is_file() && started.elapsed() < Duration::from_secs(12) {
            thread::sleep(Duration::from_millis(20));
        }
    }
    let status = Command::new(env::var_os("RUSTGIT_TEST_REAL_GIT").unwrap()).args(args).status().unwrap();
    std::process::exit(status.code().unwrap_or(1));
}
'@ | Set-Content -LiteralPath $shimSource -Encoding utf8
& (Join-Path $env:USERPROFILE '.cargo/bin/rustc.exe') $shimSource -o (Join-Path $shim 'git.exe')
if($LASTEXITCODE -ne 0){throw 'Cannot build the Git timing fixture.'}
$env:PATH=$shim+[IO.Path]::PathSeparator+$env:PATH
$taskProcess=$null
try{
    Start-Rejected 'preview'
    [IO.File]::WriteAllText($env:RUSTGIT_TEST_FILE_GATE,'wait')
    [PushSmokeInput]::Click($taskMain,610,160)
    Wait-Rejected {Test-Path -LiteralPath $env:RUSTGIT_TEST_FILE_STARTED}
    Capture-Rejected '01-loading-commit-files.png' $taskMain
    Remove-Item -LiteralPath $env:RUSTGIT_TEST_FILE_GATE
    Wait-Rejected {(Read-RejectedLog) -match "STATE kind=Selection .*selected_id=$commit"}
    Capture-Rejected '02-file-scrollbar-top.png' $taskMain
    [PushSmokeInput]::Drag($taskMain,1538,180,1538,615)
    Capture-Rejected '03-file-scrollbar-bottom.png' $taskMain
    [PushSmokeInput]::Wheel($taskMain,1390,420,4800)
    Start-Sleep -Milliseconds 180
    [PushSmokeInput]::Click($taskMain,1300,165)
    Wait-Rejected {(Read-RejectedLog).Contains('STATE kind=CommitPreview')}
    Capture-Rejected '04-diff-tab-and-inline-insertions.png' $taskMain
    [PushSmokeInput]::Click($taskMain,380,64)
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR active=0 order=[0, 18446744073709551615]')}
    Capture-Rejected '05-log-and-inactive-diff-tab.png' $taskMain
    [PushSmokeInput]::Click($taskMain,500,64)
    $tab=[regex]::Matches((Read-RejectedLog),'EDITOR_TAB id=18446744073709551615 x=([\d.]+) y=([\d.]+) width=([\d.]+)')[-1]
    $closeX=[int]([double]$tab.Groups[1].Value+[double]$tab.Groups[3].Value-16)
    [PushSmokeInput]::Click($taskMain,$closeX,64)
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR closed id=18446744073709551615 order=[0]')}
    Capture-Rejected '05b-closed-diff-tab.png' $taskMain
    [PushSmokeInput]::Click($taskMain,610,134)
    Wait-Rejected {(Read-RejectedLog) -match "STATE kind=Selection .*selected_id=$emptyCommit"}
    Capture-Rejected '06-empty-commit.png' $taskMain

    [PushSmokeInput]::Click($taskMain,165,184)
    Start-Sleep -Milliseconds 100
    [PushSmokeInput]::Keys($taskMain,[int[]]@(115))
    Wait-Rejected {(Read-RejectedLog) -match 'PROJECT file="README.md"'}
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR_TAB id=1 ')}
    Capture-Rejected '06b-markdown-controls.png' $taskMain
    [PushSmokeInput]::Click($taskMain,1467,64)
    Wait-Rejected {(Read-RejectedLog).Contains('MARKDOWN mode=Split') -and (Read-RejectedLog).Contains('MARKDOWN rendered')}
    Capture-Rejected '07-markdown-split.png' $taskMain
    [PushSmokeInput]::Drag($taskMain,948,504,770,504)
    Wait-Rejected {(Read-RejectedLog) -match 'MARKDOWN splitter_ratio=0\.[23]\d\d'}
    Capture-Rejected '07b-markdown-resized.png' $taskMain
    [PushSmokeInput]::Key($taskMain,35,$false,$true)
    [PushSmokeInput]::Keys($taskMain,[int[]]@(13,13))
    [PushSmokeInput]::Type($taskMain,'Live draft paragraph')
    Wait-Rejected {[regex]::Matches((Read-RejectedLog),'MARKDOWN rendered ').Count -ge 2}
    [PushSmokeInput]::Click($taskMain,1493,64)
    Wait-Rejected {(Read-RejectedLog).Contains('MARKDOWN mode=Preview')}
    Wait-Rejected {
        $log = Read-RejectedLog
        $log.Contains('path="media sample.png" loaded=true') -and
        $log.Contains('path="media.svg" loaded=true') -and
        $log.Contains('path="missing.png" loaded=false')
    }
    if((Read-RejectedLog).Contains('path="late.svg"')){throw 'Markdown decoded an image outside the viewport.'}
    Capture-Rejected '08-markdown-preview.png' $taskMain
    $imageLoads=[regex]::Matches((Read-RejectedLog),'path="media.svg" loaded=true').Count
    [IO.File]::WriteAllText((Join-Path $taskRepo 'media.svg'),$testSvg.Replace('#ed8420','#a139bd'))
    Wait-Rejected {[regex]::Matches((Read-RejectedLog),'path="media.svg" loaded=true').Count -gt $imageLoads}
    Capture-Rejected '08d-markdown-updated-image.png' $taskMain
    Click-MarkdownLink 778 164
    Wait-Rejected {(Read-RejectedLog).Contains('MARKDOWN anchor=second-section')}
    Capture-Rejected '08b-markdown-heading-anchor.png' $taskMain
    if([IO.File]::ReadAllText($readme).Contains('Live draft paragraph')){throw 'Preview saved the draft to disk.'}
    Click-MarkdownLink 425 155
    Wait-Rejected {(Read-RejectedLog).Contains('MARKDOWN linked_heading tab=2 anchor=вступ-1')}
    Wait-Rejected {(Read-RejectedLog) -match 'EDITOR_GUTTER .*first_row=[5-9]\d .*'}
    Capture-Rejected '08c-linked-heading-source.png' $taskMain
    $readmeTab=[regex]::Matches((Read-RejectedLog),'EDITOR_TAB id=1 x=([\d.]+) y=([\d.]+)')[-1]
    [PushSmokeInput]::Click($taskMain,([int]([double]$readmeTab.Groups[1].Value+24)),64)
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR active=1 order=[0, 18446744073709551614, 1, 2]')}
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Click($taskMain,1441,64)
    Wait-Rejected {(Read-RejectedLog).Contains('MARKDOWN mode=Source')}
    Capture-Rejected '09-markdown-source.png' $taskMain
    @'
from pathlib import Path
from PIL import Image
import sys

root = Path(sys.argv[1])
def screenshot(name):
    return Image.open(root / name).convert("RGB")

diff = screenshot("04-diff-tab-and-inline-insertions.png")
green = (41, 68, 54)
rows = []
for y in range(150, 300):
    assert all(diff.getpixel((x, y)) != green for x in range(350, 946)), "An insertion colored the left pane"
    xs = [x for x in range(946, 1543) if diff.getpixel((x, y)) == green]
    if xs:
        assert 4 <= len(xs) <= 12 and xs[-1] - xs[0] + 1 == len(xs), "Green must cover only one space"
        assert diff.getpixel((xs[-1] + 1, y)) == (37, 50, 62), "Green must stop after the added space"
        rows.append(y)
assert len(rows) >= 45, "Missing green inline spans on the three changed lines"

def thumb_y(name):
    image = screenshot(name)
    return [y for y in range(150, 645) if image.getpixel((1537, y)) == (85, 86, 91)]

top = thumb_y("02-file-scrollbar-top.png")
bottom = thumb_y("03-file-scrollbar-bottom.png")
assert top and bottom and min(bottom) > max(top), "The scrollbar thumb did not move"

markdown = screenshot("07-markdown-split.png")
assert any(sum(markdown.getpixel((x, y)) == (43, 45, 49) for x in range(975, 1500)) > 400
           for y in range(170, 250)), "The Markdown table did not use the preview width"

images = screenshot("08-markdown-preview.png")
pixels = list(images.crop((370, 378, 620, 680)).getdata())
assert pixels.count((17, 151, 203)) > 8000, "The local raster did not render at its natural size"
assert pixels.count((237, 132, 32)) > 8000, "The local vector did not render at its natural size"
updated = screenshot("08d-markdown-updated-image.png")
pixels = list(updated.crop((370, 378, 620, 680)).getdata())
assert pixels.count((161, 57, 189)) > 8000 and (237, 132, 32) not in pixels, "The preview did not refresh a changed file"
'@ | python - $taskArtifacts
    if($LASTEXITCODE -ne 0){throw 'The preview screenshots did not match the expected visual states.'}
    [ordered]@{result='passed';fixture=$taskRepo;loading=$true;separate_diff_tab=$true;empty_commit=$true;markdown_modes=3;preview_uses_draft=$true;markdown_resized=$true;markdown_heading_anchor=$true;markdown_local_images=$true;markdown_lazy_images=$true;markdown_updated_images=$true;markdown_cross_file_heading=$true;inline_spans=$true;scrollbar_drag=$true;table_width=$true}|
        ConvertTo-Json|Tee-Object -FilePath $report
} catch {
    if($taskProcess -and -not $taskProcess.HasExited){Capture-Rejected 'failure.png' $taskMain}
    [ordered]@{result='failed';fixture=$taskRepo;error=$_.Exception.Message}|ConvertTo-Json|Set-Content -LiteralPath $report
    throw
} finally {Stop-Rejected}
