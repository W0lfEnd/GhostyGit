$ErrorActionPreference='Stop'
if($env:RUSTGIT_ISOLATED_DESKTOP -ne '1'){
    & (Join-Path $PSScriptRoot 'native-desktop.ps1') -TestScript $PSCommandPath -OutputPath 'artifacts/file-conflict-native-isolated.log'
    if($LASTEXITCODE -ne 0){throw 'The isolated file conflict test failed. Read artifacts/file-conflict-native-isolated.log.'}
    return
}
$env:RUSTGIT_INPUT_DIAGNOSTICS='1'
$taskRoot=Split-Path -Parent $PSScriptRoot
$taskRepo=Join-Path $taskRoot ('.references/file-conflict-'+[guid]::NewGuid().ToString('N'))
$taskData=$taskRepo+'-app-data'
$taskArtifacts=Join-Path $taskRoot 'artifacts/file-conflict-smoke'
[IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
$taskResult=Join-Path $taskArtifacts 'result.json'
[ordered]@{result='running';fixture=$taskRepo}|ConvertTo-Json|Set-Content -LiteralPath $taskResult
& python (Join-Path $PSScriptRoot 'create-fixture.py') $taskRepo
if($LASTEXITCODE -ne 0){throw 'Cannot create the file conflict fixture.'}
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')
function Count-Conflict([string]$Text){return [regex]::Matches((Read-RejectedLog),[regex]::Escape($Text)).Count}
function Conflict-Handle {return Find-Rejected 'File Cache Conflict'}
function Conflict-Diff {return Find-Rejected ('File Cache Conflict '+$taskMainPath)}
function Wait-Conflict([int]$Before){
    Wait-Rejected {(Conflict-Handle) -ne [IntPtr]::Zero -and (Count-Conflict 'EDITOR_CONFLICT opened id=') -gt $Before}
    $handle=Conflict-Handle
    Wait-Rejected {-not [PushSmokeInput]::IsWindowEnabled($taskMain) -and [PushSmokeInput]::GetWindow($handle,4) -eq $taskMain}
    Start-Sleep -Milliseconds 200
}
function Open-Conflict([string]$Disk){
    $before=Count-Conflict 'EDITOR_CONFLICT opened id='
    [IO.File]::WriteAllText($taskMainPath,$Disk)
    Wait-Conflict $before
}
function Wait-ConflictClosed {
    Wait-Rejected {(Conflict-Handle) -eq [IntPtr]::Zero -and [PushSmokeInput]::IsWindowEnabled($taskMain)}
    Start-Sleep -Milliseconds 150
}
function Show-ConflictDiff {
    $before=Count-Conflict 'EDITOR_CONFLICT diff_ready '
    # Traverse the three explicit dialog controls from their initial Load focus.
    [PushSmokeInput]::Keys((Conflict-Handle),[int[]]@(9,9,13))
    Wait-Rejected {(Conflict-Diff) -ne [IntPtr]::Zero -and (Count-Conflict 'EDITOR_CONFLICT diff_ready ') -gt $before}
    $handle=Conflict-Diff
    Wait-Rejected {-not [PushSmokeInput]::IsWindowEnabled((Conflict-Handle)) -and [PushSmokeInput]::GetWindow($handle,4) -eq (Conflict-Handle)}
    Start-Sleep -Milliseconds 200
}
function Save-Conflict([int]$Id){
    $before=Count-Conflict "EDITOR saved id=$Id dirty=false"
    [PushSmokeInput]::Key($taskMain,83,$false,$true)
    Wait-Rejected {(Count-Conflict "EDITOR saved id=$Id dirty=false") -gt $before}
}
function Replace-ConflictMemory([string]$Text){
    [PushSmokeInput]::Key($taskMain,65,$false,$true)
    [PushSmokeInput]::Type($taskMain,$Text)
}
function Conflict-Pane([bool]$Right){
    $paneMatches=[regex]::Matches((Read-RejectedLog),'EDITOR_GUTTER x=([-\d.]+) y=([-\d.]+) width=([-\d.]+) line_height=([-\d.]+)')
    $found=@($paneMatches | Where-Object {
        $x=[double]$_.Groups[1].Value;$y=[double]$_.Groups[2].Value
        $y -gt 90 -and $y -lt 180 -and (($Right -and $x -gt 300 -and $x -lt 600) -or (-not $Right -and $x -ge 0 -and $x -lt 100))
    })
    if(-not $found.Count){return $null}
    $parts=$found[-1].Groups
    return [pscustomobject]@{x=[int]([double]$parts[1].Value+[double]$parts[3].Value+30);y=[int]([double]$parts[2].Value+[double]$parts[4].Value/2)}
}
function Focus-ConflictPane([bool]$Right){
    $pane=Conflict-Pane $Right
    if(-not $pane){throw 'The comparison pane is unavailable.'}
    $handle=Conflict-Diff
    $readonly=if($Right){'false'}else{'true'}
    $focusEvent="EDITOR_INPUT focused=true read_only=$readonly hwnd=$($handle.ToInt64())"
    $before=Count-Conflict $focusEvent
    [PushSmokeInput]::Click($handle,$pane.x,$pane.y)
    Wait-Rejected {(Count-Conflict $focusEvent) -gt $before}
}
function Conflict-Action([int]$Index){
    $handle=(Conflict-Diff).ToInt64()
    $events=[regex]::Matches((Read-RejectedLog),"EDITOR_DIFF_ACTION index=$Index x=([-\d.]+) y=([-\d.]+) width=([-\d.]+) height=([-\d.]+) hwnd=$handle\b")
    if(-not $events.Count){return $null}
    $parts=$events[-1].Groups
    return [pscustomobject]@{x=[int]([double]$parts[1].Value+7);y=[int]([double]$parts[2].Value+7)}
}
function Wait-ConflictDiffRevision {
    $events=[regex]::Matches((Read-RejectedLog),'EDITOR_CONFLICT memory_changed revision=(\d+)')
    $revision=$events[-1].Groups[1].Value
    Wait-Rejected {(Read-RejectedLog).Contains("EDITOR_CONFLICT diff_ready revision=$revision ")}
    Start-Sleep -Milliseconds 150
}
function Count-ConflictBytes([int]$Bytes){
    return [regex]::Matches((Read-RejectedLog),"EDITOR changed id=1 dirty=true bytes=$Bytes\b").Count
}
function Check-ConflictUndoRedo([IntPtr]$Window,[string]$Expected,[string]$LastEdit){
    $short=$Expected.Substring(0,$Expected.Length-$LastEdit.Length)
    $shortBytes=[Text.Encoding]::UTF8.GetByteCount($short)
    $fullBytes=[Text.Encoding]::UTF8.GetByteCount($Expected)
    $beforeUndo=Count-Conflict 'EDITOR_UNDO reload=false'
    $beforeText=Count-ConflictBytes $shortBytes
    [PushSmokeInput]::Key($Window,90,$false,$true)
    Wait-Rejected {(Count-Conflict 'EDITOR_UNDO reload=false') -gt $beforeUndo -and (Count-ConflictBytes $shortBytes) -gt $beforeText}
    $beforeText=Count-ConflictBytes $fullBytes
    [PushSmokeInput]::Key($Window,89,$false,$true)
    Wait-Rejected {(Count-ConflictBytes $fullBytes) -gt $beforeText}
}
try {
    $taskMainPath=Join-Path $taskRepo 'src/main.rs'
    $taskReadmePath=Join-Path $taskRepo 'README.md'
    [IO.File]::WriteAllText($taskMainPath,"original main`n")
    $taskIndex=[Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index')))
    $taskHead=Test-RejectedGit $taskRepo @('rev-parse','HEAD')
    Start-Rejected 'file-conflict'
    [PushSmokeInput]::Click($taskMain,165,160)
    [PushSmokeInput]::Keys($taskMain,[int[]]@(115))
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR_REFRESH unchanged id=1')}
    Replace-ConflictMemory 'memory one'
    Open-Conflict "disk one`n"
    Capture-Rejected '01-file-cache-conflict.png' (Conflict-Handle)
    [void][PushSmokeInput]::SendMessageW($taskMain,0x10,[IntPtr]::Zero,[IntPtr]::Zero)
    if($taskProcess.HasExited -or (Conflict-Handle) -eq [IntPtr]::Zero){throw 'The disabled owner closed its active conflict dialog.'}
    Show-ConflictDiff
    Wait-Rejected {(Conflict-Pane $false) -and (Conflict-Pane $true)}
    if(-not (Read-RejectedLog).Contains('EDITOR_CONFLICT linked_document id=1 shared=true')){throw 'The comparison did not share the main file document.'}
    $beforeReadonly=Count-Conflict 'INPUT_REPLACE multiline=true read_only=true '
    Focus-ConflictPane $false
    [PushSmokeInput]::Type((Conflict-Diff),'rejected')
    Wait-Rejected {(Count-Conflict 'INPUT_REPLACE multiline=true read_only=true ') -gt $beforeReadonly}
    $beforeDiff=Count-Conflict 'EDITOR_CONFLICT diff_ready '
    Focus-ConflictPane $true
    [PushSmokeInput]::Key((Conflict-Diff),35,$false,$true)
    [PushSmokeInput]::Keys((Conflict-Diff),[int[]]@(13,9))
    [PushSmokeInput]::Type((Conflict-Diff),'shared αβγ')
    Check-ConflictUndoRedo (Conflict-Diff) "memory one`n    shared αβγ" 'shared αβγ'
    $taskMemoryRevision=[regex]::Matches((Read-RejectedLog),'EDITOR_CONFLICT memory_changed revision=(\d+)')[-1].Groups[1].Value
    Wait-Rejected {(Count-Conflict 'EDITOR_CONFLICT diff_ready ') -gt $beforeDiff -and (Read-RejectedLog).Contains("EDITOR_CONFLICT diff_ready revision=$taskMemoryRevision ")}
    $beforeDiff=Count-Conflict 'EDITOR_CONFLICT diff_ready '
    [PushSmokeInput]::Click((Conflict-Diff),98,68)
    Wait-Rejected {(Count-Conflict 'EDITOR_CONFLICT diff_ready ') -gt $beforeDiff}
    Capture-Rejected '02-show-difference.png' (Conflict-Diff)
    Wait-Rejected {(Conflict-Action 0)}
    $beforeApply=Count-Conflict 'EDITOR_CONFLICT apply index=0 append=false success=true'
    $action=Conflict-Action 0
    $diskStamp=[IO.File]::GetLastWriteTimeUtc($taskMainPath)
    [PushSmokeInput]::Click((Conflict-Diff),$action.x,$action.y)
    Wait-Rejected {(Count-Conflict 'EDITOR_CONFLICT apply index=0 append=false success=true') -gt $beforeApply}
    Wait-ConflictDiffRevision
    if([IO.File]::ReadAllText($taskMainPath) -ne "disk one`n" -or [IO.File]::GetLastWriteTimeUtc($taskMainPath) -ne $diskStamp){throw 'Accept wrote the disk file.'}
    $fullBytes=[Text.Encoding]::UTF8.GetByteCount("memory one`n    shared αβγ")
    $diskBytes=[Text.Encoding]::UTF8.GetByteCount("disk one`n")
    $beforeText=Count-ConflictBytes $fullBytes
    [PushSmokeInput]::Key((Conflict-Diff),90,$false,$true)
    Wait-Rejected {(Count-ConflictBytes $fullBytes) -gt $beforeText}
    Wait-ConflictDiffRevision
    $beforeText=Count-ConflictBytes $diskBytes
    [PushSmokeInput]::Key((Conflict-Diff),89,$false,$true)
    Wait-Rejected {(Count-ConflictBytes $diskBytes) -gt $beforeText}
    Wait-ConflictDiffRevision
    $beforeText=Count-ConflictBytes $fullBytes
    [PushSmokeInput]::Key((Conflict-Diff),90,$false,$true)
    Wait-Rejected {(Count-ConflictBytes $fullBytes) -gt $beforeText}
    Wait-ConflictDiffRevision
    $beforeApply=Count-Conflict 'EDITOR_CONFLICT apply index=0 append=true success=true'
    $action=Conflict-Action 0
    [PushSmokeInput]::ClickModified((Conflict-Diff),$action.x,$action.y,$false,$true)
    Wait-Rejected {(Count-Conflict 'EDITOR_CONFLICT apply index=0 append=true success=true') -gt $beforeApply}
    Wait-ConflictDiffRevision
    $appendBytes=[Text.Encoding]::UTF8.GetByteCount("memory one`n    shared αβγ`ndisk one`n")
    if((Count-ConflictBytes $appendBytes) -eq 0){throw 'Ctrl+Accept did not append the source block with its final newline.'}
    Capture-Rejected '05-appended-disk-block.png' (Conflict-Diff)
    $beforeText=Count-ConflictBytes $fullBytes
    [PushSmokeInput]::Key((Conflict-Diff),90,$false,$true)
    Wait-Rejected {(Count-ConflictBytes $fullBytes) -gt $beforeText}
    Wait-ConflictDiffRevision
    [PushSmokeInput]::Keys((Conflict-Diff),[int[]]@(27))
    Wait-Rejected {(Conflict-Diff) -eq [IntPtr]::Zero -and [PushSmokeInput]::IsWindowEnabled((Conflict-Handle))}
    if([PushSmokeInput]::IsWindowEnabled($taskMain)){throw 'Cancel enabled the owner behind the conflict question.'}
    [PushSmokeInput]::Keys((Conflict-Handle),[int[]]@(27))
    Wait-ConflictClosed
    if([IO.File]::ReadAllText($taskMainPath) -ne "disk one`n"){throw 'Keep changed the disk file.'}
    # Restore the editor input target after the native modal closes.
    [PushSmokeInput]::Click($taskMain,550,118)
    Start-Sleep -Milliseconds 150
    Check-ConflictUndoRedo $taskMain "memory one`n    shared αβγ" 'shared αβγ'
    Save-Conflict 1
    if([IO.File]::ReadAllText($taskMainPath) -ne "memory one`n    shared αβγ"){throw 'The linked comparison lost edits, indentation, Unicode, or shared undo history.'}

    Replace-ConflictMemory '  characterSequence: '
    Open-Conflict '  characterSequence:'
    Show-ConflictDiff
    Capture-Rejected '06-inline-space.png' (Conflict-Diff)
    @'
from PIL import Image
import sys

im = Image.open(sys.argv[1]).convert('RGB')
green = (41, 68, 54)
matches = []
for y in range(90, min(190, im.height)):
    assert all(im.getpixel((x, y)) != green for x in range(8, im.width // 2)), 'Green appeared in the old text'
    xs = [x for x in range(im.width // 2, im.width - 8) if im.getpixel((x, y)) == green]
    if xs:
        assert 4 <= len(xs) <= 12 and xs[-1] - xs[0] + 1 == len(xs), 'Green must cover only the added space'
        assert im.getpixel((xs[-1] + 1, y)) == (37, 50, 62), 'Green must stop after the added space'
        matches.append(y)
assert len(matches) >= 15, 'The added space has no green highlight in the editor diff'
'@ | python - (Join-Path $taskArtifacts '06-inline-space.png')
    if($LASTEXITCODE -ne 0){throw 'The editor diff did not highlight the added space.'}
    [PushSmokeInput]::Keys((Conflict-Diff),[int[]]@(27))
    Wait-Rejected {(Conflict-Diff) -eq [IntPtr]::Zero -and [PushSmokeInput]::IsWindowEnabled((Conflict-Handle))}
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Keys((Conflict-Handle),[int[]]@(27))
    Wait-ConflictClosed

    Replace-ConflictMemory 'memory two'
    Open-Conflict "disk two`n"
    [IO.File]::WriteAllText($taskMainPath,"disk newest`n")
    [PushSmokeInput]::Keys((Conflict-Handle),[int[]]@(13))
    Wait-ConflictClosed
    [PushSmokeInput]::Key($taskMain,35,$false,$true)
    [PushSmokeInput]::Type($taskMain,'!')
    Save-Conflict 1
    if([IO.File]::ReadAllText($taskMainPath) -ne "disk newest`n!"){throw 'Load did not read the newest file or preserve a valid caret.'}

    Replace-ConflictMemory 'memory from diff'
    Open-Conflict "disk before diff`n"
    [IO.File]::WriteAllText($taskMainPath,"disk at diff`n")
    Show-ConflictDiff
    Focus-ConflictPane $true
    [PushSmokeInput]::Key((Conflict-Diff),35,$false,$true)
    [PushSmokeInput]::Type((Conflict-Diff),' edited in diff')
    $beforeReplay=Count-Conflict 'EDITOR_CONFLICT opened id='
    [IO.File]::WriteAllText($taskMainPath,"disk changed during editing`n")
    [PushSmokeInput]::Key((Conflict-Diff),13,$false,$true)
    Wait-Conflict $beforeReplay
    if([IO.File]::ReadAllText($taskMainPath) -ne "disk changed during editing`n"){throw 'Closing the comparison overwrote a newer disk change.'}
    [PushSmokeInput]::Keys((Conflict-Handle),[int[]]@(27))
    Wait-ConflictClosed
    Save-Conflict 1
    if([IO.File]::ReadAllText($taskMainPath) -ne 'memory from diff edited in diff'){throw 'Save Memory Content lost memory text or did not adopt the compared disk version.'}

    Replace-ConflictMemory 'memory survives deletion'
    Open-Conflict "disk before deletion`n"
    Remove-Item -LiteralPath $taskMainPath
    $beforeError=Count-Conflict 'EDITOR_CONFLICT load id=1 success=false'
    [PushSmokeInput]::Keys((Conflict-Handle),[int[]]@(13))
    Wait-Rejected {(Count-Conflict 'EDITOR_CONFLICT load id=1 success=false') -gt $beforeError}
    Capture-Rejected '03-load-error-keeps-question.png' (Conflict-Handle)
    [PushSmokeInput]::Keys((Conflict-Handle),[int[]]@(27))
    Wait-ConflictClosed
    [PushSmokeInput]::Key($taskMain,83,$false,$true)
    Wait-Rejected {(Read-RejectedLog).Contains('The file no longer exists.')}
    if(Test-Path -LiteralPath $taskMainPath){throw 'Resolving a deleted file recreated it.'}
    Open-Conflict "restored disk`n"
    Remove-Item -LiteralPath $taskMainPath
    $beforeError=Count-Conflict 'EDITOR_CONFLICT diff_error message='
    [PushSmokeInput]::Keys((Conflict-Handle),[int[]]@(9,9,13))
    Wait-Rejected {(Conflict-Diff) -ne [IntPtr]::Zero -and (Count-Conflict 'EDITOR_CONFLICT diff_error message=') -gt $beforeError}
    [IO.File]::WriteAllText($taskMainPath,"restored after comparison error`n")
    $beforeDiff=Count-Conflict 'EDITOR_CONFLICT diff_ready '
    [PushSmokeInput]::Click((Conflict-Diff),98,68)
    Wait-Rejected {(Count-Conflict 'EDITOR_CONFLICT diff_ready ') -gt $beforeDiff}
    Capture-Rejected '04-comparison-retry.png' (Conflict-Diff)
    [PushSmokeInput]::Keys((Conflict-Diff),[int[]]@(27))
    Wait-Rejected {(Conflict-Diff) -eq [IntPtr]::Zero -and [PushSmokeInput]::IsWindowEnabled((Conflict-Handle))}
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Keys((Conflict-Handle),[int[]]@(9,13))
    Wait-ConflictClosed

    # Queue two dirty files while the first native modal owns the main window.
    Replace-ConflictMemory 'queued memory main'
    [PushSmokeInput]::Click($taskMain,165,186)
    [PushSmokeInput]::Keys($taskMain,[int[]]@(115))
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR active=2 ')}
    Replace-ConflictMemory 'queued memory README'
    $before=Count-Conflict 'EDITOR_CONFLICT opened id='
    [IO.File]::WriteAllText($taskMainPath,"queued disk main`n")
    [IO.File]::WriteAllText($taskReadmePath,"queued disk README`n")
    Wait-Conflict $before
    [PushSmokeInput]::Keys((Conflict-Handle),[int[]]@(13))
    Wait-Conflict ($before+1)
    [PushSmokeInput]::Keys((Conflict-Handle),[int[]]@(27))
    Wait-ConflictClosed
    Save-Conflict 2
    if([IO.File]::ReadAllText($taskReadmePath) -ne 'queued memory README' -or [IO.File]::ReadAllText($taskMainPath) -ne "queued disk main`n"){throw 'The conflict queue lost a draft or selected the wrong resolution.'}
    if([Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index'))) -ne $taskIndex){throw 'Resolving file conflicts changed the index.'}
    if((Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $taskHead){throw 'Resolving file conflicts changed HEAD.'}
    # Wait for the final file event to pass the three-second refresh interval.
    Start-Sleep -Milliseconds 3600
    $taskCpuSamples=[Collections.Generic.List[double]]::new()
    $reads=Count-Conflict 'STATE kind='
    foreach($sample in 1..3){
        $taskProcess.Refresh();$cpu=$taskProcess.TotalProcessorTime.TotalMilliseconds
        Start-Sleep -Seconds 3
        $taskProcess.Refresh()
        if((Count-Conflict 'STATE kind=') -ne $reads){throw 'File conflict handling repeated idle reads.'}
        $taskCpuSamples.Add([math]::Round($taskProcess.TotalProcessorTime.TotalMilliseconds-$cpu,2))
    }
    $taskCpu=$taskCpuSamples[-1]
    if($taskCpu -gt 125){throw 'File conflict handling exceeded its steady idle CPU limit.'}
    $working=[math]::Round($taskProcess.WorkingSet64/1MB,2);$private=[math]::Round($taskProcess.PrivateMemorySize64/1MB,2)
    [void][PushSmokeInput]::SendMessageW($taskMain,0x10,[IntPtr]::Zero,[IntPtr]::Zero)
    if(-not $taskProcess.WaitForExit(5000) -or $taskProcess.ExitCode -ne 0){throw 'The client did not close normally after resolving conflicts.'}
    if(-not $taskCopy.Wait(5000)){throw 'The conflict test left its diagnostic pipe open.'}
    [ordered]@{result='passed';fixture=$taskRepo;native_owner=$true;owner_close_blocked=$true;difference_child=$true;shared_document=$true;left_readonly=$true;right_editable=$true;accept_disk_block=$true;append_disk_block=$true;diff_apply_undo_redo=$true;disk_unwritten_by_diff=$true;newline_and_indent=$true;shared_undo_redo=$true;difference_recomputed=$true;manual_refresh=$true;retry_after_initial_error=$true;ctrl_enter_accept=$true;newer_disk_reopens_question=$true;cancel_returns_to_question=$true;keep_memory=$true;load_current_disk=$true;save_memory_content=$true;missing_file_keeps_draft=$true;two_file_queue=$true;index_head_preserved=$true;idle_cpu_ms=$taskCpu;idle_cpu_samples_ms=$taskCpuSamples;working_set_mib=$working;private_memory_mib=$private}|ConvertTo-Json|Tee-Object -FilePath $taskResult
} catch {
    if($taskProcess -and -not $taskProcess.HasExited){
        Capture-Rejected 'failure-main.png' $taskMain
        if((Conflict-Handle) -ne [IntPtr]::Zero){Capture-Rejected 'failure-question.png' (Conflict-Handle)}
        if((Conflict-Diff) -ne [IntPtr]::Zero){Capture-Rejected 'failure-diff.png' (Conflict-Diff)}
    }
    [ordered]@{result='failed';fixture=$taskRepo;error=$_.Exception.Message}|ConvertTo-Json|Set-Content -LiteralPath $taskResult
    throw
} finally {
    if($taskProcess -and -not $taskProcess.HasExited){
        if((Conflict-Diff) -ne [IntPtr]::Zero){[PushSmokeInput]::Keys((Conflict-Diff),[int[]]@(27))}
        if((Conflict-Handle) -ne [IntPtr]::Zero){[PushSmokeInput]::Keys((Conflict-Handle),[int[]]@(27))}
    }
    Stop-Rejected
}
