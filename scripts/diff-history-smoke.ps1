$ErrorActionPreference='Stop'
if($env:RUSTGIT_ISOLATED_DESKTOP -ne '1'){
    & (Join-Path $PSScriptRoot 'native-desktop.ps1') -TestScript $PSCommandPath -OutputPath 'artifacts/diff-history-native-isolated.log'
    if($LASTEXITCODE -ne 0){throw 'The isolated diff history test failed. Read artifacts/diff-history-native-isolated.log.'}
    return
}
$env:RUSTGIT_INPUT_DIAGNOSTICS='1'
$taskRoot=Split-Path -Parent $PSScriptRoot
$taskRepo=Join-Path $taskRoot ('.references/diff-history-'+[guid]::NewGuid().ToString('N'))
$taskData=$taskRepo+'-app-data'
$taskArtifacts=Join-Path $taskRoot 'artifacts/diff-history-smoke'
[IO.Directory]::CreateDirectory($taskArtifacts)|Out-Null
$taskResult=Join-Path $taskArtifacts 'result.json'
[ordered]@{result='running';fixture=$taskRepo}|ConvertTo-Json|Set-Content -LiteralPath $taskResult
& python (Join-Path $PSScriptRoot 'create-fixture.py') $taskRepo
if($LASTEXITCODE -ne 0){throw 'Cannot create the diff history fixture.'}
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
$taskOracle=Get-Content (Join-Path $taskRoot 'tests/data/diff-history-oracle.json') -Raw|ConvertFrom-Json
$taskFirst=$taskOracle.'left-apply-right-undo'
function State-Hash([string]$Text){
    $hash=[Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($Text))
    return [Convert]::ToHexString($hash).ToLowerInvariant()
}
function State-Select($State){
    $bytes=[Text.Encoding]::UTF8.GetBytes($State.text)
    $start=[Text.Encoding]::UTF8.GetString($bytes,0,$State.start).Length
    $end=[Text.Encoding]::UTF8.GetString($bytes,0,$State.end).Length
    [PushSmokeInput]::Key($comparison,36,$false,$true)
    for($i=0;$i -lt $start;$i++){[PushSmokeInput]::Key($comparison,39)}
    for($i=$start;$i -lt $end;$i++){[PushSmokeInput]::Key($comparison,39,$true)}
}
function State-History([bool]$Redo,$Before,$Expected){
    $pattern='EDITOR_HISTORY selection_only=(true|false) redo=(true|false) caret=(\d+) selection=(\d+)\.\.(\d+) sha256=([a-f0-9]+)'
    $eventCount=[regex]::Matches((Read-RejectedLog),$pattern).Count
    $revisions=[regex]::Matches((Read-RejectedLog),'EDITOR_CONFLICT memory_changed revision=').Count
    [PushSmokeInput]::Key($comparison,$(if($Redo){89}else{90}),$false,$true)
    Wait-Rejected {[regex]::Matches((Read-RejectedLog),$pattern).Count -gt $eventCount -and [regex]::Matches((Read-RejectedLog),'EDITOR_CONFLICT memory_changed revision=').Count -gt $revisions}
    $result=[regex]::Matches((Read-RejectedLog),$pattern)[-1].Groups
    if($result[1].Value -ne 'false' -or ($result[2].Value -eq 'true') -ne $Redo -or [int]$result[3].Value -ne $Expected.caret -or [int]$result[4].Value -ne $Expected.start -or [int]$result[5].Value -ne $Expected.end -or $result[6].Value -ne (State-Hash $Expected.text)){throw 'The native diff history state differs from Rebased.'}
    $request=[regex]::Matches((Read-RejectedLog),'EDITOR_HISTORY request redo=(true|false) caret=(\d+) selection=(\d+)\.\.(\d+)')[-1].Groups
    if([int]$request[2].Value -ne $Before.caret -or [int]$request[3].Value -ne $Before.start -or [int]$request[4].Value -ne $Before.end){throw 'The native diff history started from a different selection.'}
    Selection-WaitDiff
    $script:taskStates++
}
try {
    $taskMainPath=Join-Path $taskRepo 'src/main.rs'
    $disk=$taskFirst.after.text
    $memory=$taskFirst.before.text
    [IO.File]::WriteAllText($taskMainPath,$memory.Replace('memory β','initial Ω'))
    $index=[Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index')))
    $head=Test-RejectedGit $taskRepo @('rev-parse','HEAD')
    Start-Rejected 'diff-history'
    [PushSmokeInput]::Click($taskMain,165,160)
    [PushSmokeInput]::Keys($taskMain,[int[]]@(115))
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR_INPUT focused=true read_only=false')}
    [PushSmokeInput]::Key($taskMain,65,$false,$true)
    $lines=$memory.Split("`n")
    for($line=0;$line -lt $lines.Count;$line++){
        if($line -gt 0){[PushSmokeInput]::Key($taskMain,13)}
        [PushSmokeInput]::Type($taskMain,$lines[$line])
    }
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR changed id=1 dirty=true')}
    [IO.File]::WriteAllText($taskMainPath,$disk)
    Wait-Rejected {(Find-Rejected 'File Cache Conflict') -ne [IntPtr]::Zero}
    $question=Find-Rejected 'File Cache Conflict'
    Start-Sleep -Milliseconds 200
    [PushSmokeInput]::Keys($question,[int[]]@(9,9,13))
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR_CONFLICT diff_ready revision=')}
    $comparison=Find-Rejected ('File Cache Conflict '+$taskMainPath)
    Wait-Rejected {(Selection-Pane $true) -and (Selection-Pane $false)}
    Selection-Focus $true
    [PushSmokeInput]::Key($comparison,65,$false,$true)
    Selection-Focus $false
    [PushSmokeInput]::Key($comparison,65,$false,$true)
    $stamp=[IO.File]::GetLastWriteTimeUtc($taskMainPath)
    $applied=Selection-Count 'EDITOR_CONFLICT apply_selection side=0 selected=1 success=true'
    $beforeBytes=Selection-Bytes ([Text.Encoding]::UTF8.GetByteCount($disk))
    [PushSmokeInput]::ControlAltKey($comparison,82)
    Wait-Rejected {(Selection-Count 'EDITOR_CONFLICT apply_selection side=0 selected=1 success=true') -gt $applied -and (Selection-Bytes ([Text.Encoding]::UTF8.GetByteCount($disk))) -gt $beforeBytes}
    Selection-WaitDiff
    Selection-Focus $true
    State-Select $taskFirst.moved
    $taskStates=0
    State-History $false $taskFirst.moved $taskFirst.undo1
    State-Select $taskFirst.'redo-moved'
    State-History $true $taskFirst.'redo-moved' $taskFirst.redo1
    for($case=0;$case -lt 7;$case++){
        $state=$taskOracle.('mapped-position-'+$case)
        State-Select $state.moved
        State-History $false $state.moved $state.undo
        State-History $true $state.undo $state.redo
    }
    Capture-Rejected '01-foreign-editor-history.png' $comparison
    if($taskStates -ne 16){throw 'The diff history state count differs from the reference.'}
    if((Read-RejectedText $taskMainPath) -cne $disk -or [IO.File]::GetLastWriteTimeUtc($taskMainPath) -ne $stamp){throw 'Diff history wrote the disk file.'}
    [PushSmokeInput]::Key($comparison,13,$false,$true)
    Wait-Rejected {-not [PushSmokeInput]::IsWindow($comparison) -and (Find-Rejected 'File Cache Conflict') -eq [IntPtr]::Zero -and [PushSmokeInput]::IsWindowEnabled($taskMain)}
    if([Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index'))) -ne $index -or (Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $head){throw 'Diff history changed the index or HEAD.'}
    [void][PushSmokeInput]::SendMessageW($taskMain,0x10,[IntPtr]::Zero,[IntPtr]::Zero)
    if(-not $taskProcess.WaitForExit(5000) -or $taskProcess.ExitCode -ne 0 -or -not $taskCopy.Wait(5000)){throw 'The diff history test did not close normally.'}
    [ordered]@{result='passed';fixture=$taskRepo;history_actions=$taskStates;native_reference_match=$true;caret_and_selection=$true;exact_text_hash=$true;disk_unwritten=$true;index_head_preserved=$true}|ConvertTo-Json|Tee-Object -FilePath $taskResult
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
