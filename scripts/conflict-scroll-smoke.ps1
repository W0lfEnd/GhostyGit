$ErrorActionPreference='Stop'
if($env:RUSTGIT_ISOLATED_DESKTOP -ne '1'){
    & (Join-Path $PSScriptRoot 'native-desktop.ps1') -TestScript $PSCommandPath -OutputPath 'artifacts/conflict-scroll-native-isolated.log'
    if($LASTEXITCODE -ne 0){throw 'The isolated scrolling test failed. Read artifacts/conflict-scroll-native-isolated.log.'}
    return
}
$taskRoot=Split-Path -Parent $PSScriptRoot
$taskRepo=Join-Path $taskRoot ('.references/conflict-scroll-'+[guid]::NewGuid().ToString('N'))
$taskData=$taskRepo+'-app-data'
$taskArtifacts=Join-Path $taskRoot 'artifacts/conflict-scroll-smoke'
[IO.Directory]::CreateDirectory($taskArtifacts)|Out-Null
$taskResult=Join-Path $taskArtifacts 'result.json'
[ordered]@{result='running';fixture=$taskRepo}|ConvertTo-Json|Set-Content -LiteralPath $taskResult
& python (Join-Path $PSScriptRoot 'create-fixture.py') $taskRepo
if($LASTEXITCODE -ne 0){throw 'Cannot create the scroll fixture.'}
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')
function Scroll-Events {return [regex]::Matches((Read-RejectedLog),'EDITOR_SCROLL ' ).Count}
function Scroll-Memory([string]$Phase){
    $taskProcess.Refresh()
    return [ordered]@{phase=$Phase;working_set_mib=[math]::Round($taskProcess.WorkingSet64/1MB,2);private_memory_mib=[math]::Round($taskProcess.PrivateMemorySize64/1MB,2)}
}
function Scroll-State([bool]$Right){
    $readonly=if($Right){'false'}else{'true'}
    $events=[regex]::Matches((Read-RejectedLog),"EDITOR_SCROLL read_only=$readonly x=([-\d.]+) y=([-\d.]+) height=([-\d.]+) line_height=([-\d.]+) suppressed=(true|false)")
    if(-not $events.Count){return $null}
    $parts=$events[-1].Groups
    return [pscustomobject]@{x=[double]$parts[1].Value;y=[double]$parts[2].Value;height=[double]$parts[3].Value;line_height=[double]$parts[4].Value;suppressed=$parts[5].Value}
}
function Scroll-Pane([bool]$Right){
    $events=[regex]::Matches((Read-RejectedLog),'EDITOR_GUTTER x=([-\d.]+) y=([-\d.]+) width=([-\d.]+) line_height=([-\d.]+)')
    $found=@($events|Where-Object {$x=[double]$_.Groups[1].Value;$y=[double]$_.Groups[2].Value;$y -gt 90 -and $y -lt 180 -and (($Right -and $x -gt 300 -and $x -lt 600) -or (-not $Right -and $x -ge 0 -and $x -lt 100))})
    if(-not $found.Count){return $null}
    $parts=$found[-1].Groups
    return [pscustomobject]@{x=[int]([double]$parts[1].Value+[double]$parts[3].Value+30);y=[int]([double]$parts[2].Value+50)}
}
function Scroll-Apply([int]$Index){
    $events=[regex]::Matches((Read-RejectedLog),"EDITOR_DIFF_ACTION index=$Index x=([-\d.]+) y=([-\d.]+) width=([-\d.]+) height=([-\d.]+) hwnd=$($comparison.ToInt64())\b")
    if(-not $events.Count){throw 'The visible gutter action is unavailable.'}
    $parts=$events[-1].Groups
    $before=[regex]::Matches((Read-RejectedLog),'EDITOR_CONFLICT apply ').Count
    [PushSmokeInput]::Click($comparison,[int]([double]$parts[1].Value+7),[int]([double]$parts[2].Value+7))
    Wait-Rejected {[regex]::Matches((Read-RejectedLog),'EDITOR_CONFLICT apply ').Count -gt $before}
    $revision=[regex]::Matches((Read-RejectedLog),'EDITOR_CONFLICT memory_changed revision=(\d+)')[-1].Groups[1].Value
    Wait-Rejected {(Read-RejectedLog).Contains("EDITOR_CONFLICT diff_ready revision=$revision changes=2")}
    $before=[regex]::Matches((Read-RejectedLog),'EDITOR_UNDO reload=false').Count
    [PushSmokeInput]::Key($comparison,90,$false,$true)
    Wait-Rejected {[regex]::Matches((Read-RejectedLog),'EDITOR_UNDO reload=false').Count -gt $before}
    $revision=[regex]::Matches((Read-RejectedLog),'EDITOR_CONFLICT memory_changed revision=(\d+)')[-1].Groups[1].Value
    Wait-Rejected {(Read-RejectedLog).Contains("EDITOR_CONFLICT diff_ready revision=$revision changes=3")}
    Start-Sleep -Milliseconds 150
}
try {
    $taskMainPath=Join-Path $taskRepo 'src/main.rs'
    $disk=[Text.StringBuilder]::new();$memory=[Text.StringBuilder]::new()
    foreach($line in 1..200){
        $text=('Reference scroll line {0:000}' -f $line)+"`n"
        if($line -eq 5){$text=$text.TrimEnd("`n")+' '+('x'*200)+"`n"}
        [void]$disk.Append($text)
        if($line -lt 121 -or $line -gt 140){[void]$memory.Append($text)}
        if($line -eq 40){foreach($added in 1..60){[void]$memory.Append(('Inserted scroll line {0:000}' -f $added)+"`n")}}
    }
    [IO.File]::WriteAllText($taskMainPath,$memory.ToString())
    $taskIndex=[Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index')))
    $taskHead=Test-RejectedGit $taskRepo @('rev-parse','HEAD')
    Start-Rejected 'conflict-scroll'
    $memoryPhases=[Collections.Generic.List[object]]::new()
    $memoryPhases.Add((Scroll-Memory 'ready'))
    [PushSmokeInput]::Click($taskMain,165,160)
    [PushSmokeInput]::Keys($taskMain,[int[]]@(115))
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR_INPUT focused=true read_only=false')}
    $memoryPhases.Add((Scroll-Memory 'file-open'))
    [PushSmokeInput]::Type($taskMain,'!')
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR changed id=1 dirty=true')}
    [IO.File]::WriteAllText($taskMainPath,$disk.ToString())
    Wait-Rejected {(Find-Rejected 'File Cache Conflict') -ne [IntPtr]::Zero}
    $question=Find-Rejected 'File Cache Conflict'
    Start-Sleep -Milliseconds 200
    [PushSmokeInput]::Keys($question,[int[]]@(9,9,13))
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR_CONFLICT diff_ready ')}
    $comparison=Find-Rejected ('File Cache Conflict '+$taskMainPath)
    if($comparison -eq [IntPtr]::Zero){throw 'The comparison did not open.'}
    Wait-Rejected {(Scroll-Pane $true) -and (Scroll-Pane $false)}
    $memoryPhases.Add((Scroll-Memory 'comparison-open'))
    $pane=Scroll-Pane $true
    [PushSmokeInput]::Wheel($comparison,$pane.x,$pane.y,-6000)
    Wait-Rejected {(Scroll-State $true) -and (Scroll-State $false)}
    $right=Scroll-State $true;$left=Scroll-State $false
    if($right.y -lt 2200 -or $right.y -gt 3700 -or [math]::Abs(($right.y-$left.y)-1320) -gt 1 -or $left.suppressed -ne 'true'){throw "Right scrolling did not follow the reference insertion: left=$($left.y), right=$($right.y)."}
    $rightInsertion=$right.y;$leftInsertion=$left.y
    $pane=Scroll-Pane $false
    [PushSmokeInput]::Wheel($comparison,$pane.x,$pane.y,-3600)
    Wait-Rejected {(Scroll-State $false).suppressed -eq 'false' -and (Scroll-State $true).suppressed -eq 'true'}
    $right=Scroll-State $true;$left=Scroll-State $false
    if([math]::Abs(($right.y-$left.y)-880) -gt 1){throw "Left scrolling did not follow the reference deletion: left=$($left.y), right=$($right.y)."}
    $rightDeletion=$right.y;$leftDeletion=$left.y
    [PushSmokeInput]::Wheel($comparison,$pane.x,$pane.y,240,$true)
    Wait-Rejected {(Scroll-State $false).x -gt 0 -and (Scroll-State $true).x -gt 0}
    $right=Scroll-State $true;$left=Scroll-State $false
    if([math]::Abs($left.x-$right.x) -gt 1 -or $left.y -ne $leftDeletion -or $right.y -ne $rightDeletion){throw 'Horizontal synchronization changed the vertical position or used different offsets.'}
    Capture-Rejected '01-synchronized-scroll.png' $comparison
    # F7 centers the two explicit boundaries without another synchronization.
    $center=$left.height/2
    [PushSmokeInput]::Key($comparison,118)
    Wait-Rejected {[math]::Abs((Scroll-State $false).y-(40*22-$center)) -lt 1 -and [math]::Abs((Scroll-State $true).y-(40*22-$center)) -lt 1}
    [PushSmokeInput]::Key($comparison,118)
    Wait-Rejected {[math]::Abs((Scroll-State $false).y-(120*22-$center)) -lt 1 -and [math]::Abs((Scroll-State $true).y-(180*22-$center)) -lt 1}
    [PushSmokeInput]::Key($comparison,118,$true)
    Wait-Rejected {[math]::Abs((Scroll-State $false).y-(40*22-$center)) -lt 1 -and [math]::Abs((Scroll-State $true).y-(40*22-$center)) -lt 1}
    if((Scroll-State $false).suppressed -ne 'true' -or (Scroll-State $true).suppressed -ne 'true'){throw 'Difference navigation generated a feedback event.'}
    Capture-Rejected '02-insertion-navigation.png' $comparison
    $editPane=Scroll-Pane $true
    [PushSmokeInput]::Click($comparison,$editPane.x,$editPane.y)
    Start-Sleep -Milliseconds 150
    Scroll-Apply 1
    # Undo restores the caret above the insertion. The reference chooses the
    # insertion from this caret before it proceeds to the later deletion.
    $navigationBefore=[regex]::Matches((Read-RejectedLog),'EDITOR_DIFF_NAVIGATE ').Count
    [PushSmokeInput]::Key($comparison,118)
    Wait-Rejected {[regex]::Matches((Read-RejectedLog),'EDITOR_DIFF_NAVIGATE ').Count -gt $navigationBefore -and [math]::Abs((Scroll-State $false).y-(40*22-$center)) -lt 1}
    [PushSmokeInput]::Key($comparison,118)
    Wait-Rejected {[math]::Abs((Scroll-State $false).y-(120*22-$center)) -lt 1}
    Start-Sleep -Milliseconds 150
    Scroll-Apply 2
    $memoryPhases.Add((Scroll-Memory 'comparison-scrolled'))
    $events=Scroll-Events
    Start-Sleep -Milliseconds 500
    if((Scroll-Events) -ne $events){throw 'Synchronized scrolling did not settle.'}
    [PushSmokeInput]::Keys($comparison,[int[]]@(27))
    Wait-Rejected {-not [PushSmokeInput]::IsWindow($comparison) -and [PushSmokeInput]::IsWindowEnabled($question)}
    [PushSmokeInput]::Keys($question,[int[]]@(27))
    Wait-Rejected {-not [PushSmokeInput]::IsWindow($question) -and [PushSmokeInput]::IsWindowEnabled($taskMain)}
    if([IO.File]::ReadAllText($taskMainPath) -ne $disk.ToString()){throw 'Scrolling changed the disk content.'}
    # Load the disk version to close the test without a dirty-file prompt.
    $before=(Read-RejectedLog).Length
    [IO.File]::WriteAllText($taskMainPath,$disk.ToString()+"new disk`n")
    Wait-Rejected {(Find-Rejected 'File Cache Conflict') -ne [IntPtr]::Zero}
    Start-Sleep -Milliseconds 200
    [PushSmokeInput]::Keys((Find-Rejected 'File Cache Conflict'),[int[]]@(13))
    Wait-Rejected {(Read-RejectedLog).Substring($before).Contains('EDITOR_CONFLICT load id=1 success=true')}
    Wait-Rejected {(Find-Rejected 'File Cache Conflict') -eq [IntPtr]::Zero -and [PushSmokeInput]::IsWindowEnabled($taskMain)}
    Start-Sleep -Milliseconds 600
    $reads=[regex]::Matches((Read-RejectedLog),'STATE kind=').Count
    $samples=[Collections.Generic.List[double]]::new()
    foreach($sample in 1..3){
        $taskProcess.Refresh();$cpu=$taskProcess.TotalProcessorTime.TotalMilliseconds
        Start-Sleep -Seconds 3
        $taskProcess.Refresh();$samples.Add([math]::Round($taskProcess.TotalProcessorTime.TotalMilliseconds-$cpu,2))
        if([regex]::Matches((Read-RejectedLog),'STATE kind=').Count -ne $reads){throw 'Scrolling caused repeated idle reads.'}
    }
    $idle=$samples[-1]
    if($idle -gt 125){throw 'Scrolling exceeded its steady idle CPU limit.'}
    if([Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index'))) -ne $taskIndex -or (Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $taskHead){throw 'Comparison scrolling changed the index or HEAD.'}
    $working=[math]::Round($taskProcess.WorkingSet64/1MB,2);$private=[math]::Round($taskProcess.PrivateMemorySize64/1MB,2)
    $memoryPhases.Add((Scroll-Memory 'comparison-closed'))
    [void][PushSmokeInput]::SendMessageW($taskMain,0x10,[IntPtr]::Zero,[IntPtr]::Zero)
    if(-not $taskProcess.WaitForExit(5000) -or $taskProcess.ExitCode -ne 0 -or -not $taskCopy.Wait(5000)){throw 'The scroll test did not close normally.'}
    [ordered]@{result='passed';fixture=$taskRepo;right_to_left=$true;left_to_right=$true;horizontal=$true;difference_navigation=$true;accept_inserted_and_deleted_blocks=$true;no_feedback_loop=$true;insertion_offsets=@($leftInsertion,$rightInsertion);deletion_offsets=@($leftDeletion,$rightDeletion);idle_cpu_ms=$idle;idle_cpu_samples_ms=$samples;working_set_mib=$working;private_memory_mib=$private;memory_phases=$memoryPhases;index_head_preserved=$true}|ConvertTo-Json -Depth 4|Tee-Object -FilePath $taskResult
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
