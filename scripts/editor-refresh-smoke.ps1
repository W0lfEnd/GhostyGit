$ErrorActionPreference='Stop'
if($env:RUSTGIT_ISOLATED_DESKTOP -ne '1'){
    & (Join-Path $PSScriptRoot 'native-desktop.ps1') -TestScript $PSCommandPath -OutputPath 'artifacts/editor-refresh-native-isolated.log'
    if($LASTEXITCODE -ne 0){throw 'The isolated editor refresh test failed. Read artifacts/editor-refresh-native-isolated.log.'}
    return
}
$taskRoot=Split-Path -Parent $PSScriptRoot
$taskRepo=Join-Path $taskRoot ('.references/editor-refresh-'+[guid]::NewGuid().ToString('N'))
$taskData=$taskRepo+'-app-data'
$taskArtifacts=Join-Path $taskRoot 'artifacts/editor-refresh-smoke'
[IO.Directory]::CreateDirectory($taskArtifacts)|Out-Null
$taskResult=Join-Path $taskArtifacts 'result.json'
[ordered]@{result='running';fixture=$taskRepo}|ConvertTo-Json|Set-Content -LiteralPath $taskResult
& python (Join-Path $PSScriptRoot 'create-fixture.py') $taskRepo
if($LASTEXITCODE -ne 0){throw 'Cannot create the editor refresh fixture.'}
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')
function Count-Refresh([string]$Text){return [regex]::Matches((Read-RejectedLog),[regex]::Escape($Text)).Count}
function Wait-NewEvent([string]$Text,[int]$Before){Wait-Rejected {(Count-Refresh $Text) -gt $Before};Start-Sleep -Milliseconds 80}
function Wait-Active([int]$Id){
    Wait-Rejected {$events=[regex]::Matches((Read-RejectedLog),'EDITOR active=(\d+) ');$events.Count -gt 0 -and $events[-1].Groups[1].Value -eq "$Id"}
    Start-Sleep -Milliseconds 80
}
function Click-RefreshTab([int]$Id){
    $events=[regex]::Matches((Read-RejectedLog),"EDITOR_TAB id=$Id x=([\d.]+) y=([\d.]+) width=([\d.]+) height=([\d.]+)")
    if(-not $events.Count){throw "No bounds for file tab $Id."}
    $area=$events[-1]
    [PushSmokeInput]::Click($taskMain,([int][double]$area.Groups[1].Value+23),([int][double]$area.Groups[2].Value+10))
    Wait-Active $Id
}
function Save-Refresh([int]$Id){
    $before=Count-Refresh "EDITOR saved id=$Id dirty=false"
    [PushSmokeInput]::Key($taskMain,83,$false,$true)
    Wait-NewEvent "EDITOR saved id=$Id dirty=false" $before
}
function Discard-Refresh([int]$Id){
    $disk=Read-RejectedText $taskReadmePath
    [IO.File]::WriteAllText($taskReadmePath,$disk + "Updated on disk.`n")
    Wait-Rejected {(Find-Rejected 'File Cache Conflict') -ne [IntPtr]::Zero}
    [PushSmokeInput]::Keys((Find-Rejected 'File Cache Conflict'),[int[]]@(13))
    Wait-Rejected {(Find-Rejected 'File Cache Conflict') -eq [IntPtr]::Zero}
    [PushSmokeInput]::Key($taskMain,115,$false,$true)
    Wait-Rejected {(Read-RejectedLog).Contains("EDITOR closed id=$Id ")}
}
try {
    $taskMainPath=Join-Path $taskRepo 'src/main.rs'
    $taskReadmePath=Join-Path $taskRepo 'README.md'
    $taskOriginal="before αβγ after`n"
    [IO.File]::WriteAllText($taskMainPath,$taskOriginal)
    $taskIndex=[Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index')))
    $taskHead=Test-RejectedGit $taskRepo @('rev-parse','HEAD')
    Start-Rejected 'editor-refresh'
    $taskClientId=$taskProcess.Id
    [PushSmokeInput]::Click($taskMain,165,160)
    [PushSmokeInput]::Keys($taskMain,[int[]]@(115))
    Wait-Active 1
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR_REFRESH unchanged id=1')}
    [PushSmokeInput]::Key($taskMain,36,$false,$true)
    [PushSmokeInput]::Keys($taskMain,[int[]]@(39,39,39,39,39,39,39))
    $before=Count-Refresh 'EDITOR_REFRESH changed id=1 '
    [IO.File]::WriteAllText($taskMainPath,"// external`n"+$taskOriginal)
    Wait-NewEvent 'EDITOR_REFRESH changed id=1 ' $before
    [PushSmokeInput]::Type($taskMain,'X')
    Save-Refresh 1
    $taskExpected="// external`nbefore Xαβγ after`n"
    if([IO.File]::ReadAllText($taskMainPath) -ne $taskExpected){throw 'The clean reload lost the text or moved the Unicode caret.'}
    Capture-Rejected '01-clean-reload-retains-caret.png' $taskMain

    # Rewriting identical bytes must preserve undo history.
    Start-Sleep -Milliseconds 400
    $before=Count-Refresh 'EDITOR_REFRESH unchanged id=1'
    [IO.File]::WriteAllText($taskMainPath,$taskExpected)
    Wait-NewEvent 'EDITOR_REFRESH unchanged id=1' $before
    [PushSmokeInput]::Key($taskMain,90,$false,$true)
    Save-Refresh 1
    $taskExpected="// external`n"+$taskOriginal
    if([IO.File]::ReadAllText($taskMainPath) -ne $taskExpected){throw 'An unchanged disk write cleared undo history.'}

    # A format-only reload updates the saved version without clearing redo.
    $before=Count-Refresh 'EDITOR_REFRESH changed id=1 text_changed=false'
    [IO.File]::WriteAllText($taskMainPath,$taskExpected.Replace("`n","`r`n"),[Text.UTF8Encoding]::new($true))
    Wait-NewEvent 'EDITOR_REFRESH changed id=1 text_changed=false' $before
    [PushSmokeInput]::Key($taskMain,89,$false,$true)
    Save-Refresh 1
    $taskExpected="// external`nbefore Xαβγ after`n"
    $taskBytes=[IO.File]::ReadAllBytes($taskMainPath)
    if($taskBytes[0] -ne 239 -or $taskBytes[1] -ne 187 -or $taskBytes[2] -ne 191 -or [Text.Encoding]::UTF8.GetString($taskBytes) -match '(?<!\r)\n'){throw 'The reload did not adopt BOM and CRLF.'}
    if([IO.File]::ReadAllText($taskMainPath).Replace("`r`n","`n") -ne $taskExpected){throw 'A format-only reload cleared redo history.'}

    # The external reload itself remains undoable. Redo restores its mapped caret.
    [PushSmokeInput]::Key($taskMain,90,$false,$true)
    [PushSmokeInput]::Key($taskMain,90,$false,$true)
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR_UNDO reload=true')}
    Save-Refresh 1
    if([IO.File]::ReadAllText($taskMainPath).Replace("`r`n","`n") -ne $taskOriginal){throw 'Undo did not restore the text before the external reload.'}
    [PushSmokeInput]::Key($taskMain,89,$false,$true)
    [PushSmokeInput]::Type($taskMain,'Z')
    Save-Refresh 1
    $taskExpected="// external`nbefore Zαβγ after`n"
    if([IO.File]::ReadAllText($taskMainPath).Replace("`r`n","`n") -ne $taskExpected){throw 'Redo did not restore the reload caret.'}

    [PushSmokeInput]::Click($taskMain,165,186)
    [PushSmokeInput]::Keys($taskMain,[int[]]@(115))
    Wait-Active 2
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR_REFRESH unchanged id=2')}
    Start-Sleep -Milliseconds 500
    $beforeReads=Count-Refresh 'STATE kind=EditorRefresh '
    $beforeStatus=Count-Refresh 'STATE kind=Status '
    [IO.File]::WriteAllText((Join-Path $taskRepo 'unrelated.txt'),"unrelated`n")
    Wait-NewEvent 'STATE kind=Status ' $beforeStatus
    Start-Sleep -Milliseconds 500
    if((Count-Refresh 'STATE kind=EditorRefresh ') -ne $beforeReads){throw 'An unrelated file caused editor reads.'}

    # Inactive clean tabs reload without taking focus from the active editor.
    $before=Count-Refresh 'EDITOR_REFRESH changed id=1 '
    [IO.File]::WriteAllText($taskMainPath,"inactive`n"+$taskExpected)
    Wait-NewEvent 'EDITOR_REFRESH changed id=1 ' $before
    [PushSmokeInput]::Key($taskMain,35,$false,$true)
    [PushSmokeInput]::Type($taskMain,'readme draft')
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR changed id=2 dirty=true')}
    Click-RefreshTab 1
    [PushSmokeInput]::Type($taskMain,'Y')
    Save-Refresh 1
    $taskExpected="inactive`n// external`nbefore ZYαβγ after`n"
    if([IO.File]::ReadAllText($taskMainPath) -ne $taskExpected){throw 'The inactive tab did not reload or retain its caret.'}
    Wait-Rejected {(Read-RejectedText $taskReadmePath) -clike '*readme draft'}

    # Large clean files shape visible lines. Shrinking the file clamps the view and caret.
    $before=Count-Refresh 'EDITOR_REFRESH changed id=1 '
    $taskLarge=((0..9999|ForEach-Object {"line-{0:D5}" -f $_}) -join "`n")+"`n"
    [IO.File]::WriteAllText($taskMainPath,$taskLarge)
    Wait-NewEvent 'EDITOR_REFRESH changed id=1 ' $before
    [PushSmokeInput]::Key($taskMain,35,$false,$true)
    Wait-Rejected {(Read-RejectedLog) -match 'EDITOR rows=10001 shaped=\d+ first_row=99\d\d'}
    $taskShape=[regex]::Matches((Read-RejectedLog),'EDITOR rows=10001 shaped=(\d+) first_row=(\d+)')[-1]
    if([int]$taskShape.Groups[1].Value -gt 60){throw 'The file editor shaped more than the visible lines.'}
    Capture-Rejected '02-large-file-visible-lines.png' $taskMain
    $taskGutterPattern='EDITOR_GUTTER x=([-\d.]+) y=([-\d.]+) width=([-\d.]+) line_height=([-\d.]+) first_row=(\d+) first_y=([-\d.]+) rows=(\d+) shaped=(\d+) text_x=([-\d.]+)'
    function Last-Gutter {
        $found=[regex]::Matches((Read-RejectedLog),$taskGutterPattern)
        if(-not $found.Count){throw 'The file gutter bounds are unavailable.'}
        $parts=$found[-1].Groups
        return [pscustomobject]@{x=[double]$parts[1].Value;y=[double]$parts[2].Value;width=[double]$parts[3].Value;height=[double]$parts[4].Value;first=[int]$parts[5].Value;first_y=[double]$parts[6].Value;rows=[int]$parts[7].Value;shaped=[int]$parts[8].Value;text_x=[double]$parts[9].Value}
    }
    $taskGutter=Last-Gutter
    if($taskGutter.height -ne 22 -or $taskGutter.width -lt 67 -or $taskGutter.shaped -gt 60){throw 'The file gutter differs from its layout or visible-line limit.'}
    $taskGutterX=[int]($taskGutter.x+18)
    $taskGutterY=[int]($taskGutter.first_y+2.5*$taskGutter.height)
    $taskGutterRow=$taskGutter.first+2
    [PushSmokeInput]::Click($taskMain,$taskGutterX,$taskGutterY)
    Wait-Rejected {(Read-RejectedLog).Contains("EDITOR_LINE_SELECTION first=$taskGutterRow last=$taskGutterRow ")}
    [PushSmokeInput]::Type($taskMain,'G')
    [PushSmokeInput]::Keys($taskMain,[int[]]@(13))
    Save-Refresh 1
    $taskLarge=$taskLarge.Replace(("line-{0:D5}`n" -f $taskGutterRow),"G`n")
    if([IO.File]::ReadAllText($taskMainPath) -ne $taskLarge){throw 'Clicking a line number selected the wrong text.'}
    Wait-Rejected {(Last-Gutter).rows -eq 10001}
    $taskGutter=Last-Gutter
    $taskDragFirst=$taskGutter.first+5
    $taskDragLast=$taskDragFirst+2
    [PushSmokeInput]::Drag($taskMain,$taskGutterX,[int]($taskGutter.first_y+5.5*$taskGutter.height),$taskGutterX,[int]($taskGutter.first_y+7.5*$taskGutter.height))
    Wait-Rejected {(Read-RejectedLog).Contains("EDITOR_LINE_SELECTION first=$taskDragFirst last=$taskDragLast ")}
    Capture-Rejected '02-line-number-drag.png' $taskMain
    [PushSmokeInput]::Type($taskMain,'D')
    [PushSmokeInput]::Keys($taskMain,[int[]]@(13))
    Save-Refresh 1
    $taskRemoved=($taskDragFirst..$taskDragLast | ForEach-Object {"line-{0:D5}`n" -f $_}) -join ''
    $taskLarge=$taskLarge.Replace($taskRemoved,"D`n")
    if([IO.File]::ReadAllText($taskMainPath) -ne $taskLarge){throw 'Dragging line numbers selected the wrong text.'}

    $before=Count-Refresh 'EDITOR_REFRESH changed id=1 '
    $taskLong=('x'*1000)+'TAIL'
    [IO.File]::WriteAllText($taskMainPath,$taskLong+"`n")
    Wait-NewEvent 'EDITOR_REFRESH changed id=1 ' $before
    [PushSmokeInput]::Key($taskMain,36,$false,$true)
    [PushSmokeInput]::Keys($taskMain,[int[]]@(35))
    Wait-Rejected { (Last-Gutter).rows -eq 2 -and (Last-Gutter).text_x -lt (Last-Gutter).x }
    if((Last-Gutter).x -ne $taskGutter.x){throw 'Horizontal scrolling moved the line-number gutter.'}
    Capture-Rejected '02-horizontal-gutter-fixed.png' $taskMain
    [PushSmokeInput]::Type($taskMain,'Z')
    Save-Refresh 1
    if([IO.File]::ReadAllText($taskMainPath) -ne $taskLong+"Z`n"){throw 'Horizontal scrolling changed the caret position.'}
    [PushSmokeInput]::Key($taskMain,36,$false,$true)
    Wait-Rejected { [math]::Abs((Last-Gutter).text_x-(Last-Gutter).x-(Last-Gutter).width) -lt 1 }
    [PushSmokeInput]::Key($taskMain,35,$false,$true)
    $before=Count-Refresh 'EDITOR_REFRESH changed id=1 '
    [IO.File]::WriteAllText($taskMainPath,"short`n")
    Wait-NewEvent 'EDITOR_REFRESH changed id=1 ' $before
    [PushSmokeInput]::Type($taskMain,'tail')
    Save-Refresh 1
    if([IO.File]::ReadAllText($taskMainPath) -ne "short`ntail"){throw 'Shrinking the file did not clamp the caret.'}
    Click-RefreshTab 2
    $before=Count-Refresh 'EDITOR changed id=2 dirty=true'
    [PushSmokeInput]::Type($taskMain,'unsaved refresh draft')
    Wait-NewEvent 'EDITOR changed id=2 dirty=true' $before

    $beforeStatus=Count-Refresh 'STATE kind=Status '
    [IO.File]::WriteAllText($taskReadmePath,"disk README`n")
    Wait-NewEvent 'STATE kind=Status ' $beforeStatus
    Wait-Rejected {(Find-Rejected 'File Cache Conflict') -ne [IntPtr]::Zero -and -not [PushSmokeInput]::IsWindowEnabled($taskMain)}
    [PushSmokeInput]::Keys((Find-Rejected 'File Cache Conflict'),[int[]]@(27))
    Wait-Rejected {(Find-Rejected 'File Cache Conflict') -eq [IntPtr]::Zero -and [PushSmokeInput]::IsWindowEnabled($taskMain)}
    Capture-Rejected '02-dirty-draft-survives-external-write.png' $taskMain
    if([IO.File]::ReadAllText($taskReadmePath) -ne "disk README`n"){throw 'The dirty editor overwrote disk content.'}
    Discard-Refresh 2
    Wait-Active 1

    Remove-Item -LiteralPath $taskMainPath
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR closed id=1 order=[0]')}
    [IO.File]::WriteAllText($taskMainPath,"will delete`n")
    Start-Sleep -Milliseconds 800
    [PushSmokeInput]::Click($taskMain,165,160)
    [PushSmokeInput]::Keys($taskMain,[int[]]@(115))
    Wait-Active 3
    [PushSmokeInput]::Key($taskMain,35,$false,$true)
    [PushSmokeInput]::Type($taskMain,'retained after deletion')
    $beforeStatus=Count-Refresh 'STATE kind=Status '
    Remove-Item -LiteralPath $taskMainPath
    Wait-NewEvent 'STATE kind=Status ' $beforeStatus
    if((Read-RejectedLog).Contains('EDITOR closed id=3 ')){throw 'Deletion closed a dirty editor.'}
    [PushSmokeInput]::Key($taskMain,83,$false,$true)
    Wait-Rejected {(Read-RejectedLog).Contains('The file no longer exists.')}
    Capture-Rejected '03-dirty-draft-survives-deletion.png' $taskMain
    if(Test-Path -LiteralPath $taskMainPath){throw 'Saving recreated the removed file.'}
    # Restore the deleted fixture externally before saving its retained draft.
    [IO.File]::WriteAllText($taskMainPath,"will delete`n")
    Save-Refresh 3
    [PushSmokeInput]::Key($taskMain,115,$false,$true)
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR closed id=3 ')}

    Start-Sleep -Milliseconds 700
    $beforeReads=Count-Refresh 'STATE kind='
    $taskProcess.Refresh();$beforeCpu=$taskProcess.TotalProcessorTime.TotalMilliseconds
    Start-Sleep -Seconds 3
    $taskProcess.Refresh()
    $taskIdle=[math]::Round($taskProcess.TotalProcessorTime.TotalMilliseconds-$beforeCpu,2)
    if((Count-Refresh 'STATE kind=') -ne $beforeReads){throw 'The idle editor repeated reads.'}
    if($taskIdle -gt 125){throw 'The idle editor exceeded its CPU limit.'}
    $taskWorking=[math]::Round($taskProcess.WorkingSet64/1MB,2)
    $taskPrivate=[math]::Round($taskProcess.PrivateMemorySize64/1MB,2)
    if([Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index'))) -ne $taskIndex){throw 'Refreshing changed the index.'}
    if((Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $taskHead){throw 'Refreshing changed HEAD.'}
    [void][PushSmokeInput]::SendMessageW($taskMain,0x10,[IntPtr]::Zero,[IntPtr]::Zero)
    if(-not $taskProcess.WaitForExit(5000) -or $taskProcess.ExitCode -ne 0){throw 'The refreshed editor did not close normally.'}
    if(-not $taskCopy.Wait(5000)){throw 'The refreshed editor left its diagnostic pipe open.'}
    [ordered]@{result='passed';fixture=$taskRepo;clean_reload=$true;unicode_caret=$true;unchanged_preserves_undo=$true;format_change_preserves_redo=$true;external_reload_undo_redo=$true;bom_crlf_adopted=$true;inactive_tab_reload=$true;unrelated_changes_skip_reads=$true;large_file_visible_lines=$true;visible_line_numbers=$true;gutter_line_selection=$true;gutter_drag_selection=$true;horizontal_gutter_fixed=$true;long_line_caret=$true;file_shrink_clamps_caret=$true;dirty_write_preserves_draft=$true;clean_deletion_closes_tab=$true;dirty_deletion_keeps_tab=$true;index_head_preserved=$true;idle_cpu_ms=$taskIdle;working_set_mib=$taskWorking;private_memory_mib=$taskPrivate}|ConvertTo-Json|Tee-Object -FilePath $taskResult
} catch {
    if($taskProcess -and -not $taskProcess.HasExited){Capture-Rejected 'failure.png' $taskMain}
    [ordered]@{result='failed';fixture=$taskRepo;error=$_.Exception.Message}|ConvertTo-Json|Set-Content -LiteralPath $taskResult
    throw
} finally {
    if($taskProcess -and $taskProcess.HasExited -and -not $taskCopy.IsCompleted){
        Get-CimInstance Win32_Process -Filter "ParentProcessId=$taskClientId AND Name='git.exe'" | ForEach-Object {Stop-Process -Id $_.ProcessId -ErrorAction SilentlyContinue}
    }
    Stop-Rejected
}
