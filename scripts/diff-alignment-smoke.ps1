$ErrorActionPreference='Stop'
if($env:RUSTGIT_ISOLATED_DESKTOP -ne '1'){
    & (Join-Path $PSScriptRoot 'native-desktop.ps1') -TestScript $PSCommandPath -OutputPath 'artifacts/diff-alignment-native-isolated.log'
    if($LASTEXITCODE -ne 0){throw 'The isolated alignment test failed. Read artifacts/diff-alignment-native-isolated.log.'}
    return
}
$taskRoot=Split-Path -Parent $PSScriptRoot
$taskRepo=Join-Path $taskRoot ('.references/diff-alignment-'+[guid]::NewGuid().ToString('N'))
$taskData=$taskRepo+'-app-data'
$taskArtifacts=Join-Path $taskRoot 'artifacts/diff-alignment-smoke'
[IO.Directory]::CreateDirectory($taskArtifacts)|Out-Null
$taskResult=Join-Path $taskArtifacts 'result.json'
[ordered]@{result='running';fixture=$taskRepo}|ConvertTo-Json|Set-Content -LiteralPath $taskResult
& python (Join-Path $PSScriptRoot 'create-fixture.py') $taskRepo
if($LASTEXITCODE -ne 0){throw 'Cannot create the alignment fixture.'}
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')
function Alignment-Count([string]$Text){return [regex]::Matches((Read-RejectedLog),[regex]::Escape($Text)).Count}
function Alignment-Pane([bool]$Right){
    $events=[regex]::Matches((Read-RejectedLog),'EDITOR_GUTTER x=([-\d.]+) y=([-\d.]+) width=([-\d.]+) line_height=([-\d.]+) first_row=\d+ first_y=([-\d.]+) rows=\d+ shaped=\d+ text_x=([-\d.]+)')
    $found=@($events|Where-Object {$x=[double]$_.Groups[1].Value;$y=[double]$_.Groups[2].Value;$y -gt 90 -and $y -lt 180 -and (($Right -and $x -gt 300 -and $x -lt 600) -or (-not $Right -and $x -ge 0 -and $x -lt 100))})
    if(-not $found.Count){return $null}
    $parts=$found[-1].Groups
    return [pscustomobject]@{x=[int][double]$parts[6].Value+35;y=[int][double]$parts[2].Value+11}
}
function Alignment-Scroll([bool]$Right){
    $readOnly=if($Right){'false'}else{'true'}
    $events=[regex]::Matches((Read-RejectedLog),"EDITOR_SCROLL read_only=$readOnly x=([-\d.]+) y=([-\d.]+) height=([-\d.]+) line_height=([-\d.]+) suppressed=(true|false)")
    if(-not $events.Count){return $null}
    return [double]$events[-1].Groups[2].Value
}
function Alignment-Menu([bool]$Right=$true){
    $pane=Alignment-Pane $Right
    $before=Alignment-Count 'EDITOR_DIFF_MENU row=0 '
    [PushSmokeInput]::RightClick($comparison,$pane.x,$pane.y)
    Wait-Rejected {(Find-Rejected 'Diff Context') -ne [IntPtr]::Zero -and (Alignment-Count 'EDITOR_DIFF_MENU row=0 ') -gt $before}
    $menu=Find-Rejected 'Diff Context'
    Wait-Rejected {[PushSmokeInput]::IsWindowEnabled($comparison) -and [PushSmokeInput]::GetWindow($menu,4) -eq $comparison}
    Start-Sleep -Milliseconds 150
    return $menu
}
function Alignment-Choose([IntPtr]$Menu,[int]$Row){
    $y=6+24*$Row+12
    if($Row -ge 2){$y+=9}
    if($Row -ge 3){$y+=9}
    [PushSmokeInput]::Click($Menu,135,$y)
    Wait-Rejected {-not [PushSmokeInput]::IsWindow($Menu)}
    Start-Sleep -Milliseconds 150
}
function Alignment-Rediff {
    $revision=[regex]::Matches((Read-RejectedLog),'EDITOR_CONFLICT memory_changed revision=(\d+)')[-1].Groups[1].Value
    Wait-Rejected {(Read-RejectedLog).Contains("EDITOR_CONFLICT diff_ready revision=$revision ")}
    Start-Sleep -Milliseconds 150
}
try {
    $taskMainPath=Join-Path $taskRepo 'src/main.rs'
    $disk=[Text.StringBuilder]::new();$memory=[Text.StringBuilder]::new();$inserted=[Text.StringBuilder]::new()
    foreach($line in 1..200){
        $text=('Reference scroll line {0:000}' -f $line)+"`n"
        [void]$disk.Append($text)
        if($line -lt 121 -or $line -gt 140){[void]$memory.Append($text)}
        if($line -eq 40){foreach($added in 1..60){$text=('Inserted scroll line {0:000}' -f $added)+"`n";[void]$memory.Append($text);[void]$inserted.Append($text)}}
    }
    $draft=$memory.ToString()+'!'
    [IO.File]::WriteAllText($taskMainPath,$memory.ToString())
    $index=[Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index')))
    $head=Test-RejectedGit $taskRepo @('rev-parse','HEAD')
    Start-Rejected 'diff-alignment'
    [PushSmokeInput]::Click($taskMain,165,160)
    [PushSmokeInput]::Keys($taskMain,[int[]]@(115))
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR_INPUT focused=true read_only=false')}
    [PushSmokeInput]::Key($taskMain,35,$false,$true)
    [PushSmokeInput]::Type($taskMain,'!')
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR changed id=1 dirty=true')}
    [IO.File]::WriteAllText($taskMainPath,$disk.ToString())
    Wait-Rejected {(Find-Rejected 'File Cache Conflict') -ne [IntPtr]::Zero}
    $question=Find-Rejected 'File Cache Conflict'
    Start-Sleep -Milliseconds 200
    [PushSmokeInput]::Keys($question,[int[]]@(9,9,13))
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR_CONFLICT diff_ready revision=1 changes=3')}
    $comparison=Find-Rejected ('File Cache Conflict '+$taskMainPath)
    Wait-Rejected {(Alignment-Pane $true) -and (Alignment-Pane $false)}
    $menu=Alignment-Menu
    Capture-Rejected '01-default-menu.png' $menu
    Alignment-Choose $menu 4
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR_DIFF_MODE aligned=true sync=true') -and (Read-RejectedLog).Contains('EDITOR_PROJECTION read_only=true logical_rows=201 visual_rows=261 padding=1') -and (Read-RejectedLog).Contains('EDITOR_PROJECTION read_only=false logical_rows=241 visual_rows=261 padding=1')}
    $pane=Alignment-Pane $true
    [PushSmokeInput]::Wheel($comparison,$pane.x,$pane.y,-6000)
    Wait-Rejected {(Alignment-Scroll $true) -gt 2000 -and [math]::Abs((Alignment-Scroll $true)-(Alignment-Scroll $false)) -lt 1}
    Capture-Rejected '02-aligned-scroll.png' $comparison
    # The caret remains at the beginning after wheel scrolling.
    # F7 visits the first change before the later deletion.
    [PushSmokeInput]::Key($comparison,118)
    Wait-Rejected {[math]::Abs((Alignment-Scroll $true)-(Alignment-Scroll $false)) -lt 1 -and (Alignment-Scroll $true) -lt 1000}
    [PushSmokeInput]::Key($comparison,118)
    Wait-Rejected {[math]::Abs((Alignment-Scroll $true)-(Alignment-Scroll $false)) -lt 1 -and (Alignment-Scroll $true) -gt 4000}
    [PushSmokeInput]::Key($comparison,118,$true)
    Wait-Rejected {[math]::Abs((Alignment-Scroll $true)-(Alignment-Scroll $false)) -lt 1 -and (Alignment-Scroll $true) -lt 1000}
    Capture-Rejected '02-aligned-insertion.png' $comparison
    $menu=Alignment-Menu
    if(-not (Read-RejectedLog).Contains('EDITOR_DIFF_MENU row=5 label="Synchronize Scrolling" enabled=false checked=true')){throw 'Alignment did not force synchronized scrolling.'}
    Capture-Rejected '03-aligned-menu.png' $menu
    [PushSmokeInput]::Click($menu,135,156)
    Start-Sleep -Milliseconds 150
    if(-not [PushSmokeInput]::IsWindow($menu)){throw 'A disabled menu item closed the popup.'}
    # End skips disabled Sync and selects Align.
    [PushSmokeInput]::Keys($menu,[int[]]@(35,13))
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR_DIFF_MODE aligned=false sync=true') -and -not [PushSmokeInput]::IsWindow($menu)}
    $menu=Alignment-Menu
    Alignment-Choose $menu 5
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR_DIFF_MODE aligned=false sync=false')}
    $left=Alignment-Scroll $false
    $right=Alignment-Scroll $true
    $pane=Alignment-Pane $true
    [PushSmokeInput]::Wheel($comparison,$pane.x,$pane.y,1200)
    Wait-Rejected {(Alignment-Scroll $true) -lt $right}
    if((Alignment-Scroll $false) -ne $left){throw 'The disabled synchronization moved the other editor.'}
    $menu=Alignment-Menu
    Alignment-Choose $menu 4
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR_DIFF_MODE aligned=true sync=false')}
    $pane=Alignment-Pane $false
    [PushSmokeInput]::Wheel($comparison,$pane.x,$pane.y,-1200)
    Wait-Rejected {[math]::Abs((Alignment-Scroll $true)-(Alignment-Scroll $false)) -lt 1}
    $menu=Alignment-Menu $false
    [PushSmokeInput]::Keys($menu,[int[]]@(27))
    Wait-Rejected {-not [PushSmokeInput]::IsWindow($menu)}
    # Select every real document row. Padding must not become document text.
    $pane=Alignment-Pane $true
    [PushSmokeInput]::Click($comparison,$pane.x,$pane.y)
    [PushSmokeInput]::Key($comparison,65,$false,$true)
    $before=Alignment-Count 'EDITOR_CONFLICT apply_selection side=1 selected=3 success=true'
    $menu=Alignment-Menu
    Alignment-Choose $menu 0
    Wait-Rejected {(Alignment-Count 'EDITOR_CONFLICT apply_selection side=1 selected=3 success=true') -gt $before}
    Alignment-Rediff
    if([IO.File]::ReadAllText($taskMainPath) -ne $disk.ToString()){throw 'Accept wrote the disk file before Save.'}
    [PushSmokeInput]::Key($comparison,90,$false,$true)
    Alignment-Rediff
    [PushSmokeInput]::Key($comparison,65,$false,$true)
    $before=Alignment-Count 'EDITOR_CONFLICT apply_selection side=1 selected=2 success=true'
    $menu=Alignment-Menu
    Alignment-Choose $menu 1
    Wait-Rejected {(Alignment-Count 'EDITOR_CONFLICT apply_selection side=1 selected=2 success=true') -gt $before}
    Alignment-Rediff
    # Append restores the deleted lines and retains both the inserted lines and draft.
    $expected=$disk.ToString().Replace("Reference scroll line 040`n",("Reference scroll line 040`n"+$inserted.ToString()))+"!`n"
    [PushSmokeInput]::Key($comparison,13,$false,$true)
    Wait-Rejected {-not [PushSmokeInput]::IsWindow($comparison) -and (Find-Rejected 'File Cache Conflict') -eq [IntPtr]::Zero}
    [PushSmokeInput]::Click($taskMain,550,118)
    [PushSmokeInput]::Key($taskMain,83,$false,$true)
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR saved id=1 dirty=false')}
    if([IO.File]::ReadAllText($taskMainPath) -ne $expected){throw 'Aligned selection inserted padding text or changed the Append result.'}
    if([Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index'))) -ne $index -or (Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $head){throw 'Alignment changed the index or HEAD.'}
    [void][PushSmokeInput]::SendMessageW($taskMain,0x10,[IntPtr]::Zero,[IntPtr]::Zero)
    if(-not $taskProcess.WaitForExit(5000) -or $taskProcess.ExitCode -ne 0 -or -not $taskCopy.Wait(5000)){throw 'The alignment test did not close normally.'}
    [ordered]@{result='passed';fixture=$taskRepo;aligned_rows=261;forced_sync=$true;independent_scroll=$true;aligned_navigation=$true;disabled_menu_keyboard=$true;context_accept_append=$true;group_undo=$true;padding_not_in_document=$true;index_head_preserved=$true}|ConvertTo-Json|Tee-Object -FilePath $taskResult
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
