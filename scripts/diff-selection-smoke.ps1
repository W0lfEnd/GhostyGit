$ErrorActionPreference='Stop'
if($env:RUSTGIT_ISOLATED_DESKTOP -ne '1'){
    & (Join-Path $PSScriptRoot 'native-desktop.ps1') -TestScript $PSCommandPath -OutputPath 'artifacts/diff-selection-native-isolated.log'
    if($LASTEXITCODE -ne 0){throw 'The isolated selection test failed. Read artifacts/diff-selection-native-isolated.log.'}
    return
}
$env:RUSTGIT_INPUT_DIAGNOSTICS='1'
$taskRoot=Split-Path -Parent $PSScriptRoot
$taskRepo=Join-Path $taskRoot ('.references/diff-selection-'+[guid]::NewGuid().ToString('N'))
$taskData=$taskRepo+'-app-data'
$taskArtifacts=Join-Path $taskRoot 'artifacts/diff-selection-smoke'
[IO.Directory]::CreateDirectory($taskArtifacts)|Out-Null
$taskResult=Join-Path $taskArtifacts 'result.json'
[ordered]@{result='running';fixture=$taskRepo}|ConvertTo-Json|Set-Content -LiteralPath $taskResult
& python (Join-Path $PSScriptRoot 'create-fixture.py') $taskRepo
if($LASTEXITCODE -ne 0){throw 'Cannot create the selection fixture.'}
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')
function Selection-Count([string]$Text){return [regex]::Matches((Read-RejectedLog),[regex]::Escape($Text)).Count}
function Selection-Pane([bool]$Right){
    $events=[regex]::Matches((Read-RejectedLog),'EDITOR_GUTTER x=([-\d.]+) y=([-\d.]+) width=([-\d.]+) line_height=([-\d.]+) first_row=\d+ first_y=([-\d.]+) rows=\d+ shaped=\d+ text_x=([-\d.]+)')
    $found=@($events|Where-Object {$x=[double]$_.Groups[1].Value;$y=[double]$_.Groups[2].Value;$y -gt 90 -and $y -lt 180 -and (($Right -and $x -gt 300 -and $x -lt 600) -or (-not $Right -and $x -ge 0 -and $x -lt 100))})
    if(-not $found.Count){return $null}
    $parts=$found[-1].Groups
    return [pscustomobject]@{x=[int][double]$parts[6].Value;y=[int][double]$parts[2].Value;line_height=[double]$parts[4].Value}
}
function Selection-Focus([bool]$Right){
    $pane=Selection-Pane $Right
    $readOnly=if($Right){'false'}else{'true'}
    $before=Selection-Count "EDITOR_INPUT focused=true read_only=$readOnly hwnd=$($comparison.ToInt64())"
    [PushSmokeInput]::Click($comparison,$pane.x+24,$pane.y+11)
    Wait-Rejected {(Selection-Count "EDITOR_INPUT focused=true read_only=$readOnly hwnd=$($comparison.ToInt64())") -gt $before}
}
function Selection-Bytes([int]$Bytes){return [regex]::Matches((Read-RejectedLog),"EDITOR changed id=1 dirty=true bytes=$Bytes\b").Count}
function Selection-WaitDiff {
    $revision=[regex]::Matches((Read-RejectedLog),'EDITOR_CONFLICT memory_changed revision=(\d+)')[-1].Groups[1].Value
    Wait-Rejected {(Read-RejectedLog).Contains("EDITOR_CONFLICT diff_ready revision=$revision ")}
    Start-Sleep -Milliseconds 150
}
function Selection-Apply([int]$Side,[int]$Count,[string]$Expected){
    $before=Selection-Count "EDITOR_CONFLICT apply_selection side=$Side selected=$Count success=true"
    $bytes=[Text.Encoding]::UTF8.GetByteCount($Expected)
    $beforeBytes=Selection-Bytes $bytes
    [PushSmokeInput]::ControlAltKey($comparison,82)
    Wait-Rejected {(Selection-Count "EDITOR_CONFLICT apply_selection side=$Side selected=$Count success=true") -gt $before -and (Selection-Bytes $bytes) -gt $beforeBytes}
    Selection-WaitDiff
}
function Selection-Undo([string]$Expected,[bool]$Redo=$false){
    $bytes=[Text.Encoding]::UTF8.GetByteCount($Expected)
    $before=Selection-Bytes $bytes
    [PushSmokeInput]::Key($comparison,$(if($Redo){89}else{90}),$false,$true)
    Wait-Rejected {(Selection-Bytes $bytes) -gt $before}
    Selection-WaitDiff
}
try {
    $taskMainPath=Join-Path $taskRepo 'src/main.rs'
    $disk="header`ndisk α`nkeep middle`ndisk β`ntail`n"
    $memory="header`nmemory α`nkeep middle`nmemory β`ntail`n"
    $draft=$memory+'!'
    [IO.File]::WriteAllText($taskMainPath,$memory)
    $index=[Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index')))
    $head=Test-RejectedGit $taskRepo @('rev-parse','HEAD')
    Start-Rejected 'diff-selection'
    [PushSmokeInput]::Click($taskMain,165,160)
    [PushSmokeInput]::Keys($taskMain,[int[]]@(115))
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR_INPUT focused=true read_only=false')}
    [PushSmokeInput]::Key($taskMain,35,$false,$true)
    [PushSmokeInput]::Type($taskMain,'!')
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR changed id=1 dirty=true')}
    [IO.File]::WriteAllText($taskMainPath,$disk)
    Wait-Rejected {(Find-Rejected 'File Cache Conflict') -ne [IntPtr]::Zero}
    $question=Find-Rejected 'File Cache Conflict'
    Start-Sleep -Milliseconds 200
    [PushSmokeInput]::Keys($question,[int[]]@(9,9,13))
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR_CONFLICT diff_ready revision=1 changes=3')}
    $comparison=Find-Rejected ('File Cache Conflict '+$taskMainPath)
    Wait-Rejected {(Selection-Pane $true) -and (Selection-Pane $false)}
    $action=[regex]::Matches((Read-RejectedLog),"EDITOR_DIFF_ACTION index=0 x=([-\d.]+) y=([-\d.]+) width=([-\d.]+) height=([-\d.]+) hwnd=$($comparison.ToInt64())\b")[-1].Groups
    [PushSmokeInput]::Move($comparison,[int]([double]$action[1].Value+7),[int]([double]$action[2].Value+7))
    Start-Sleep -Milliseconds 200
    [PushSmokeInput]::Move($comparison,[int]([double]$action[1].Value+7),[int]([double]$action[2].Value+7))
    Start-Sleep -Milliseconds 800
    Capture-Rejected '00-accept-tooltip.png' $comparison
    $rightPane=Selection-Pane $true
    [PushSmokeInput]::Move($comparison,$rightPane.x+24,$rightPane.y+11)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::WithControl($comparison,[Action]{
        [PushSmokeInput]::Move($comparison,[int]([double]$action[1].Value+7),[int]([double]$action[2].Value+7))
        Start-Sleep -Milliseconds 200
        [PushSmokeInput]::Move($comparison,[int]([double]$action[1].Value+7),[int]([double]$action[2].Value+7))
        Start-Sleep -Milliseconds 800
        Capture-Rejected '00-append-tooltip.png' $comparison
    })
    Selection-Focus $true
    [PushSmokeInput]::Key($comparison,65,$false,$true)
    $stamp=[IO.File]::GetLastWriteTimeUtc($taskMainPath)
    Selection-Apply 1 3 $disk
    Capture-Rejected '01-accepted-selection.png' $comparison
    Selection-Undo $draft
    Selection-Undo $disk $true
    Selection-Undo $draft
    Selection-Focus $false
    [PushSmokeInput]::Key($comparison,65,$false,$true)
    $before=Selection-Count 'EDITOR changed id=1 '
    [PushSmokeInput]::ControlAltKey($comparison,65)
    Start-Sleep -Milliseconds 250
    if((Selection-Count 'EDITOR changed id=1 ') -ne $before){throw 'The shortcut for the readonly target changed a document.'}
    Selection-Apply 0 3 $disk
    Selection-Focus $true
    Selection-Undo $draft
    # The selection ends at the next line start. That line remains selected in Rebased.
    $pane=Selection-Pane $true
    [PushSmokeInput]::Drag($comparison,$pane.x,$pane.y+11,$pane.x,$pane.y+33)
    Start-Sleep -Milliseconds 150
    $partial="header`ndisk α`nkeep middle`nmemory β`ntail`n!"
    Selection-Apply 1 1 $partial
    Capture-Rejected '02-inclusive-end-line.png' $comparison
    if([IO.File]::ReadAllText($taskMainPath) -ne $disk -or [IO.File]::GetLastWriteTimeUtc($taskMainPath) -ne $stamp){throw 'A selected-block operation wrote the disk file.'}
    [PushSmokeInput]::Key($comparison,13,$false,$true)
    Wait-Rejected {-not [PushSmokeInput]::IsWindow($comparison) -and (Find-Rejected 'File Cache Conflict') -eq [IntPtr]::Zero -and [PushSmokeInput]::IsWindowEnabled($taskMain)}
    [PushSmokeInput]::Click($taskMain,550,118)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Key($taskMain,83,$false,$true)
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR saved id=1 dirty=false')}
    if([IO.File]::ReadAllText($taskMainPath) -ne $partial){throw 'Selected-block application changed an unselected block or lost its draft.'}
    if([Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index'))) -ne $index -or (Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $head){throw 'Selected-block application changed the index or HEAD.'}
    [void][PushSmokeInput]::SendMessageW($taskMain,0x10,[IntPtr]::Zero,[IntPtr]::Zero)
    if(-not $taskProcess.WaitForExit(5000) -or $taskProcess.ExitCode -ne 0 -or -not $taskCopy.Wait(5000)){throw 'The selected-block test did not close normally.'}
    [ordered]@{result='passed';fixture=$taskRepo;right_selection=$true;left_selection=$true;group_undo_redo=$true;inclusive_end_line=$true;readonly_shortcut_consumed=$true;unselected_blocks_preserved=$true;disk_unwritten_before_save=$true;index_head_preserved=$true}|ConvertTo-Json|Tee-Object -FilePath $taskResult
} catch {
    if($taskProcess -and -not $taskProcess.HasExited){
        $comparison=Find-Rejected ('File Cache Conflict '+$taskMainPath)
        if($comparison -ne [IntPtr]::Zero){Capture-Rejected 'failure-comparison.png' $comparison}
        Capture-Rejected 'failure-main.png' $taskMain
    }
    [ordered]@{result='failed';fixture=$taskRepo;error=$_.Exception.Message}|ConvertTo-Json|Set-Content -LiteralPath $taskResult
    throw
} finally {
    if($taskProcess -and -not $taskProcess.HasExited){
        $comparison=Find-Rejected ('File Cache Conflict '+$taskMainPath)
        if($comparison -ne [IntPtr]::Zero){[PushSmokeInput]::Keys($comparison,[int[]]@(27))}
        $question=Find-Rejected 'File Cache Conflict'
        if($question -ne [IntPtr]::Zero){[PushSmokeInput]::Keys($question,[int[]]@(27))}
    }
    Stop-Rejected
}
