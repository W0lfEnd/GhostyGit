$ErrorActionPreference='Stop'
if($env:RUSTGIT_ISOLATED_DESKTOP -ne '1'){
    & (Join-Path $PSScriptRoot 'native-desktop.ps1') -TestScript $PSCommandPath -OutputPath 'artifacts/diff-folding-native-isolated.log'
    if($LASTEXITCODE -ne 0){throw 'The isolated folding test failed. Read artifacts/diff-folding-native-isolated.log.'}
    return
}
$taskRoot=Split-Path -Parent $PSScriptRoot
$taskRepo=Join-Path $taskRoot ('.references/diff-folding-'+[guid]::NewGuid().ToString('N'))
$taskData=$taskRepo+'-app-data'
$taskArtifacts=Join-Path $taskRoot 'artifacts/diff-folding-smoke'
[IO.Directory]::CreateDirectory($taskArtifacts)|Out-Null
$taskResult=Join-Path $taskArtifacts 'result.json'
[ordered]@{result='running';fixture=$taskRepo}|ConvertTo-Json|Set-Content -LiteralPath $taskResult
& python (Join-Path $PSScriptRoot 'create-fixture.py') $taskRepo
if($LASTEXITCODE -ne 0){throw 'Cannot create the folding fixture.'}
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')
function Folding-Count([string]$Text){return [regex]::Matches((Read-RejectedLog),[regex]::Escape($Text)).Count}
function Folding-Pane {
    $events=[regex]::Matches((Read-RejectedLog),'EDITOR_GUTTER x=([-\d.]+) y=([-\d.]+) width=([-\d.]+) line_height=([-\d.]+) first_row=(\d+) first_y=([-\d.]+) rows=\d+ shaped=\d+ text_x=([-\d.]+)')
    $found=@($events|Where-Object {[double]$_.Groups[1].Value -gt 300 -and [double]$_.Groups[1].Value -lt 600 -and [double]$_.Groups[2].Value -gt 90 -and [double]$_.Groups[2].Value -lt 180})
    if(-not $found.Count){return $null}
    $g=$found[-1].Groups
    return [pscustomobject]@{x=[int][double]$g[7].Value+24;y=[int][double]$g[2].Value+11;first=[int]$g[5].Value;first_y=[double]$g[6].Value}
}
function Folding-Rows([bool]$Right){
    $readOnly=if($Right){'false'}else{'true'}
    $events=[regex]::Matches((Read-RejectedLog),"EDITOR_PROJECTION read_only=$readOnly logical_rows=\d+ visual_rows=(\d+) padding=\d+")
    if(-not $events.Count){return -1}
    return [int]$events[-1].Groups[1].Value
}
function Folding-Scroll([bool]$Right){
    $readOnly=if($Right){'false'}else{'true'}
    $events=[regex]::Matches((Read-RejectedLog),"EDITOR_SCROLL read_only=$readOnly x=([-\d.]+) y=([-\d.]+) height=([-\d.]+) line_height=([-\d.]+) suppressed=(true|false)")
    if(-not $events.Count){return $null}
    return [double]$events[-1].Groups[2].Value
}
function Folding-WaitRows([int]$Left,[int]$Right){
    Wait-Rejected {(Folding-Rows $false) -eq $Left -and (Folding-Rows $true) -eq $Right}
    Start-Sleep -Milliseconds 150
}
function Folding-Top {
    # Shift+F7 has no target at the first change. Scroll explicitly to expose
    # the complete prefix separator without moving the protected caret.
    $pane=Folding-Pane
    [PushSmokeInput]::Wheel($comparison,$pane.x,$pane.y,12000)
    Wait-Rejected {(Folding-Scroll $true) -eq 0 -and (Folding-Scroll $false) -eq 0}
    Start-Sleep -Milliseconds 150
}
function Folding-Menu([int]$Y=-1){
    $pane=Folding-Pane
    if($Y -lt 0){$Y=$pane.y}
    $before=Folding-Count 'EDITOR_DIFF_MENU row=0 '
    [PushSmokeInput]::RightClick($comparison,$pane.x,$Y)
    Wait-Rejected {(Find-Rejected 'Diff Context') -ne [IntPtr]::Zero -and (Folding-Count 'EDITOR_DIFF_MENU row=0 ') -gt $before}
    Start-Sleep -Milliseconds 150
    return Find-Rejected 'Diff Context'
}
function Folding-Choose([IntPtr]$Menu,[int]$Row){
    $y=6+24*$Row+12
    if($Row -ge 2){$y+=9}
    if($Row -ge 3){$y+=9}
    [PushSmokeInput]::Click($Menu,135,$y)
    Wait-Rejected {-not [PushSmokeInput]::IsWindow($Menu)}
    Start-Sleep -Milliseconds 150
}
function Folding-Rediff {
    $revision=[regex]::Matches((Read-RejectedLog),'EDITOR_CONFLICT memory_changed revision=(\d+)')[-1].Groups[1].Value
    Wait-Rejected {(Read-RejectedLog).Contains("EDITOR_CONFLICT diff_ready revision=$revision ")}
    Start-Sleep -Milliseconds 150
}
function Folding-ClickWave([bool]$Right){
    $readOnly=if($Right){'false'}else{'true'}
    $events=[regex]::Matches((Read-RejectedLog),"EDITOR_FOLD group=0 x=([-\d.]+) y=([-\d.]+) width=([-\d.]+) hwnd=$($comparison.ToInt64()) read_only=$readOnly")
    if(-not $events.Count){throw 'The first fold separator is unavailable.'}
    $g=$events[-1].Groups
    $before=Folding-Count 'EDITOR_FOLD_EXPAND '
    $pane=Folding-Pane
    [PushSmokeInput]::Click($comparison,[int][double]$g[1].Value+60,$pane.y)
    Wait-Rejected {(Folding-Count 'EDITOR_FOLD_EXPAND ') -gt $before}
}
function Folding-CaretAtChange {
    $pane=Folding-Pane
    [PushSmokeInput]::Click($comparison,$pane.x,$pane.y)
    [PushSmokeInput]::Key($comparison,36,$false,$true)
    [PushSmokeInput]::Keys($comparison,[int[]]@(1..40|ForEach-Object {40}))
    Start-Sleep -Milliseconds 200
    $pane=Folding-Pane
    return [int]($pane.first_y+(40-$pane.first)*22+11)
}
try {
    $taskMainPath=Join-Path $taskRepo 'src/main.rs'
    $disk=[Text.StringBuilder]::new();$memory=[Text.StringBuilder]::new()
    foreach($line in 1..200){
        $text=('Reference scroll line {0:000}' -f $line)+"`n"
        [void]$disk.Append($text)
        if($line -lt 121 -or $line -gt 140){[void]$memory.Append($text)}
        if($line -eq 40){foreach($added in 1..60){[void]$memory.Append(('Inserted scroll line {0:000}' -f $added)+"`n")}}
    }
    $draft=$memory.ToString()+'!'
    [IO.File]::WriteAllText($taskMainPath,$memory.ToString())
    $index=[Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index')))
    $head=Test-RejectedGit $taskRepo @('rev-parse','HEAD')
    Start-Rejected 'diff-folding'
    [PushSmokeInput]::Click($taskMain,165,160)
    [PushSmokeInput]::Keys($taskMain,[int[]]@(115))
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR_INPUT focused=true read_only=false')}
    [PushSmokeInput]::Key($taskMain,35,$false,$true)
    [PushSmokeInput]::Type($taskMain,'!')
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR changed id=1 dirty=true')}
    [IO.File]::WriteAllText($taskMainPath,$disk.ToString())
    Wait-Rejected {(Find-Rejected 'File Cache Conflict') -ne [IntPtr]::Zero}
    Start-Sleep -Milliseconds 200
    [PushSmokeInput]::Keys((Find-Rejected 'File Cache Conflict'),[int[]]@(9,9,13))
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR_CONFLICT diff_ready revision=1 changes=3')}
    $comparison=Find-Rejected ('File Cache Conflict '+$taskMainPath)
    Wait-Rejected {(Folding-Pane)}
    $y=Folding-CaretAtChange
    Folding-Choose (Folding-Menu $y) 3
    Folding-WaitRows 44 84
    [PushSmokeInput]::Key($comparison,118,$true)
    Folding-Top
    Start-Sleep -Milliseconds 150
    Capture-Rejected '01-collapsed.png' $comparison
    Folding-ClickWave $false
    Folding-WaitRows 48 88
    Capture-Rejected '02-four-more-context-lines.png' $comparison
    Folding-ClickWave $true
    Folding-WaitRows 56 96
    Folding-ClickWave $false
    Folding-WaitRows 79 119
    # A caret at the file start must keep the prefix visible when collapsing again.
    Folding-Choose (Folding-Menu) 3
    Folding-WaitRows 201 241
    $pane=Folding-Pane
    [PushSmokeInput]::Click($comparison,$pane.x,$pane.y)
    [PushSmokeInput]::Key($comparison,36,$false,$true)
    Folding-Choose (Folding-Menu) 3
    Folding-WaitRows 79 119
    Capture-Rejected '03-protected-caret.png' $comparison
    Folding-Choose (Folding-Menu) 3
    $y=Folding-CaretAtChange
    Folding-Choose (Folding-Menu $y) 3
    Folding-WaitRows 44 84
    [PushSmokeInput]::Type($comparison,'?')
    Folding-Rediff
    Folding-WaitRows 44 84
    [PushSmokeInput]::Key($comparison,90,$false,$true)
    Folding-Rediff
    [PushSmokeInput]::Key($comparison,13)
    Folding-Rediff
    Folding-WaitRows 44 85
    [PushSmokeInput]::Key($comparison,90,$false,$true)
    Folding-Rediff
    Folding-WaitRows 44 84
    [PushSmokeInput]::Key($comparison,118,$true)
    Folding-Top
    Start-Sleep -Milliseconds 150
    $pane=Folding-Pane
    [PushSmokeInput]::Wheel($comparison,$pane.x,$pane.y,-1200)
    Wait-Rejected {(Folding-Scroll $true) -gt 500 -and (Folding-Scroll $false) -gt 0 -and (Folding-Scroll $false) -lt 110}
    [PushSmokeInput]::Key($comparison,118,$true)
    Folding-Top
    Start-Sleep -Milliseconds 150
    Folding-Choose (Folding-Menu) 4
    Folding-WaitRows 104 104
    $pane=Folding-Pane
    [PushSmokeInput]::Wheel($comparison,$pane.x,$pane.y,-1200)
    Wait-Rejected {(Folding-Scroll $true) -gt 500 -and [math]::Abs((Folding-Scroll $true)-(Folding-Scroll $false)) -lt 1}
    Capture-Rejected '04-aligned-and-collapsed.png' $comparison
    [PushSmokeInput]::Key($comparison,65,$false,$true)
    $before=Folding-Count 'EDITOR_CONFLICT apply_selection side=1 selected=3 success=true'
    Folding-Choose (Folding-Menu) 0
    Wait-Rejected {(Folding-Count 'EDITOR_CONFLICT apply_selection side=1 selected=3 success=true') -gt $before}
    Folding-Rediff
    [PushSmokeInput]::Key($comparison,90,$false,$true)
    Folding-Rediff
    if([IO.File]::ReadAllText($taskMainPath) -ne $disk.ToString()){throw 'Folding or editing wrote the disk file before Save.'}
    [PushSmokeInput]::Key($comparison,13,$false,$true)
    Wait-Rejected {-not [PushSmokeInput]::IsWindow($comparison) -and (Find-Rejected 'File Cache Conflict') -eq [IntPtr]::Zero}
    [PushSmokeInput]::Click($taskMain,550,118)
    [PushSmokeInput]::Key($taskMain,83,$false,$true)
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR saved id=1 dirty=false')}
    if([IO.File]::ReadAllText($taskMainPath) -ne $draft){throw 'Folding, rediff, or undo changed the saved draft.'}
    if([Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index'))) -ne $index -or (Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $head){throw 'Folding changed the index or HEAD.'}
    [void][PushSmokeInput]::SendMessageW($taskMain,0x10,[IntPtr]::Zero,[IntPtr]::Zero)
    if(-not $taskProcess.WaitForExit(5000) -or $taskProcess.ExitCode -ne 0 -or -not $taskCopy.Wait(5000)){throw 'The folding test did not close normally.'}
    [ordered]@{result='passed';fixture=$taskRepo;nested_contexts=@(4,8,16);paired_expansion=$true;caret_protection=$true;rediff_edits=$true;folded_scroll=$true;aligned_collapsed_rows=104;group_accept_undo=$true;exact_saved_text=$true;index_head_preserved=$true}|ConvertTo-Json|Tee-Object -FilePath $taskResult
} catch {
    if($taskProcess -and -not $taskProcess.HasExited -and $comparison -and [PushSmokeInput]::IsWindow($comparison)){Capture-Rejected 'failure-comparison.png' $comparison}
    [ordered]@{result='failed';fixture=$taskRepo;error=$_.Exception.Message}|ConvertTo-Json|Set-Content -LiteralPath $taskResult
    throw
} finally {
    if($taskProcess -and -not $taskProcess.HasExited){
        $menu=Find-Rejected 'Diff Context'
        if($menu -ne [IntPtr]::Zero){[PushSmokeInput]::Keys($menu,[int[]]@(27))}
        $comparison=Find-Rejected ('File Cache Conflict '+$taskMainPath)
        if($comparison -ne [IntPtr]::Zero){[PushSmokeInput]::Keys($comparison,[int[]]@(27))}
        $question=Find-Rejected 'File Cache Conflict'
        if($question -ne [IntPtr]::Zero){[PushSmokeInput]::Keys($question,[int[]]@(27))}
    }
    Stop-Rejected
}
