$ErrorActionPreference='Stop'
$taskRoot=Split-Path -Parent $PSScriptRoot
$taskArtifacts=Join-Path $taskRoot 'artifacts\progress-smoke'
[IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
$taskResult=Join-Path $taskArtifacts 'result.json'
[ordered]@{result='running'} | ConvertTo-Json | Set-Content -LiteralPath $taskResult
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')
$taskCases=[Collections.Generic.List[object]]::new()
function Prepare-Progress([string]$Mode) {
    $script:taskFixture=Join-Path $taskRoot ('.references\progress-'+$Mode+'-'+[guid]::NewGuid().ToString('N'))
    $known=(& python (Join-Path $PSScriptRoot 'progress-fixture.py') $taskFixture $Mode) | ConvertFrom-Json
    if($LASTEXITCODE -ne 0){throw "Cannot create the $Mode progress fixture."}
    $script:taskKnown=$known;$script:taskRepo=$known.repo;$script:taskData=$known.data;$script:taskControls=$known.controls
    $taskCases.Add([ordered]@{mode=$Mode;fixture=$taskFixture})
}
function Release-Progress([string]$Name='release') {[IO.File]::WriteAllText((Join-Path $taskControls $Name),'continue')}
function Wait-Fraction([string]$Fraction) {Wait-Rejected {(Read-RejectedLog).Contains("fraction=Some($Fraction)")}}
function Start-Opening {
    $script:taskLog=Join-Path $taskArtifacts 'opening.log'
    $info=[Diagnostics.ProcessStartInfo]::new();$info.FileName=Join-Path $taskRoot 'target\release\ghostygit.exe'
    $info.ArgumentList.Add($taskRepo);$info.Environment['RUSTGIT_WATCH_DIAGNOSTICS']='1';$info.Environment['RUSTGIT_DATA_DIR']=$taskData
    $info.UseShellExecute=$false;$info.RedirectStandardError=$true
    $script:taskProcess=[Diagnostics.Process]::Start($info)
    $script:taskStream=[IO.FileStream]::new($taskLog,[IO.FileMode]::Create,[IO.FileAccess]::Write,[IO.FileShare]::ReadWrite,1,$true)
    $script:taskCopy=$taskProcess.StandardError.BaseStream.CopyToAsync($taskStream)
    Wait-Rejected {([PushSmokeInput]::FindMain($taskProcess.Id)) -ne [IntPtr]::Zero}
    $script:taskMain=[PushSmokeInput]::FindMain($taskProcess.Id)
}
try {
    Prepare-Progress 'fetch'
    $taskIndex=[Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index')))
    $taskWork=[IO.File]::ReadAllText((Join-Path $taskRepo 'src/main.rs'))
    Start-Rejected 'fetch'
    [PushSmokeInput]::Click($taskMain,140,104)
    Wait-Rejected {(Read-RejectedLog) -match 'PROGRESS event=visible .*fraction=None.*cancellable=false'}
    $shown=[regex]::Match((Read-RejectedLog),'PROGRESS event=visible .*elapsed_ms=(\d+)')
    if(-not $shown.Success -or [int]$shown.Groups[1].Value -lt 300){throw 'Progress appeared before the reference delay.'}
    Capture-Rejected '01-indeterminate.png' $taskMain
    $taskProcess.Refresh();$cpuStart=$taskProcess.TotalProcessorTime.TotalMilliseconds
    $cpuWatch=[Diagnostics.Stopwatch]::StartNew();Start-Sleep -Seconds 1;$cpuWatch.Stop();$taskProcess.Refresh()
    $taskAnimationCpu=[math]::Round(($taskProcess.TotalProcessorTime.TotalMilliseconds-$cpuStart)*1000/$cpuWatch.ElapsedMilliseconds,2)
    [PushSmokeInput]::Click($taskMain,1400,904)
    Wait-Rejected {(Find-Rejected 'Background Tasks') -ne [IntPtr]::Zero}
    $taskDetails=Find-Rejected 'Background Tasks'
    if(-not [PushSmokeInput]::IsWindowEnabled($taskMain) -or [PushSmokeInput]::GetWindow($taskDetails,4) -ne $taskMain){throw 'The background task popup has the wrong owner or blocks its parent.'}
    Release-Progress 'count';Wait-Fraction '0.025'
    Release-Progress 'compress';Wait-Fraction '0.1'
    Release-Progress 'receive';Wait-Fraction '0.55'
    Capture-Rejected '02-determinate-details.png' $taskDetails
    [PushSmokeInput]::Keys($taskDetails,[int[]]@(27))
    Wait-Rejected {(Find-Rejected 'Background Tasks') -eq [IntPtr]::Zero}
    Release-Progress 'resolve';Wait-Fraction '0.99'
    Capture-Rejected '03-final-stage.png' $taskMain
    Release-Progress
    Wait-Rejected {(Read-RejectedLog).Contains('STATE kind=Mutation') -and (Read-RejectedLog).Contains('PROGRESS event=update idle=true')}
    if((Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $taskKnown.head -or [Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index'))) -ne $taskIndex -or [IO.File]::ReadAllText((Join-Path $taskRepo 'src/main.rs')) -cne $taskWork){throw 'Fetch progress changed local data.'}
    Capture-Rejected '04-completed.png' $taskMain
    Start-Sleep -Seconds 2;$quiet=(Read-RejectedLog).Length;Start-Sleep -Seconds 2
    if((Read-RejectedLog).Length -ne $quiet){throw 'Progress kept updating while idle.'}
    Stop-Rejected

    Prepare-Progress 'opening'
    $taskIndex=[Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index')))
    Start-Opening
    Wait-Rejected {(Read-RejectedLog) -match 'PROGRESS event=visible .*cancellable=true'}
    Capture-Rejected '05-cancellable-opening.png' $taskMain
    $taskCancelWatch=[Diagnostics.Stopwatch]::StartNew()
    [PushSmokeInput]::Click($taskMain,1560,904)
    Wait-Rejected {(Read-RejectedLog).Contains('PROGRESS event=cancel ') -and (Read-RejectedLog).Contains('PROGRESS event=update idle=true')}
    $taskCancelWatch.Stop();$taskCancelMs=$taskCancelWatch.ElapsedMilliseconds
    if($taskCancelMs -gt 2000){throw 'Progress cancellation did not return promptly.'}
    Start-Sleep -Milliseconds 500
    if((Read-RejectedLog).Contains('FEEDBACK error=true')){throw 'Cancelling progress showed an error notification.'}
    if([Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index'))) -ne $taskIndex){throw 'Cancelling the initial read changed the index.'}
    Capture-Rejected '06-cancelled.png' $taskMain
    Release-Progress
    Stop-Rejected

    Prepare-Progress 'modal'
    Start-Rejected 'modal'
    [PushSmokeInput]::Click($taskMain,104,182)
    Start-Sleep -Milliseconds 200
    [PushSmokeInput]::Click($taskMain,214,64)
    Start-Sleep -Milliseconds 250
    [PushSmokeInput]::Click($taskMain,140,141)
    Start-Sleep -Milliseconds 200
    [PushSmokeInput]::Key($taskMain,121,$true)
    Start-Sleep -Milliseconds 180
    [PushSmokeInput]::DirectKeys($taskMain,[int[]]@(36,40,40,40,40,13))
    Wait-Rejected {(Find-Rejected 'Remove All Stashes?') -ne [IntPtr]::Zero}
    [PushSmokeInput]::Keys((Find-Rejected 'Remove All Stashes?'),[int[]]@(13))
    Wait-Rejected {(Find-Rejected 'Clearing stashes…') -ne [IntPtr]::Zero}
    $taskModal=Find-Rejected 'Clearing stashes…'
    if([PushSmokeInput]::IsWindowEnabled($taskMain) -or [PushSmokeInput]::GetWindow($taskModal,4) -ne $taskMain){throw 'Modal progress did not disable its owner.'}
    Capture-Rejected '07-modal.png' $taskModal
    [PushSmokeInput]::Keys($taskModal,[int[]]@(27))
    [void][PushSmokeInput]::SendMessageW($taskMain,0x10,[IntPtr]::Zero,[IntPtr]::Zero)
    Start-Sleep -Milliseconds 250
    if($taskProcess.HasExited -or (Find-Rejected 'Clearing stashes…') -eq [IntPtr]::Zero){throw 'A non-cancellable task closed through Escape or its parent.'}
    Release-Progress
    Wait-Rejected {(Find-Rejected 'Clearing stashes…') -eq [IntPtr]::Zero -and [PushSmokeInput]::IsWindowEnabled($taskMain)}
    Wait-Rejected {-not (Test-RejectedGit $taskRepo @('stash','list','--format=%H'))}
    Capture-Rejected '08-modal-completed.png' $taskMain
    $taskProcess.Refresh()
    $taskImmediatePrivate=$taskProcess.PrivateMemorySize64
    Start-Sleep -Seconds 5
    $quiet=(Read-RejectedLog).Length
    $idleStart=$taskProcess.TotalProcessorTime.TotalMilliseconds
    Start-Sleep -Seconds 2;$taskProcess.Refresh()
    if((Read-RejectedLog).Length -ne $quiet){throw 'Modal progress kept updating after completion.'}
    [ordered]@{result='passed';cases=$taskCases;cancel_read_ms=$taskCancelMs;indeterminate_cpu_ms_per_second=$taskAnimationCpu;idle_cpu_ms_over_two_seconds=[math]::Round($taskProcess.TotalProcessorTime.TotalMilliseconds-$idleStart,2);working_set_mib=[math]::Round($taskProcess.WorkingSet64/1MB,2);private_immediately_after_modal_mib=[math]::Round($taskImmediatePrivate/1MB,2);private_after_idle_mib=[math]::Round($taskProcess.PrivateMemorySize64/1MB,2);checks=@('300ms delayed indicator','indeterminate until stderr progress','reference stage fractions','background details and Escape','read cancellation without an error','modal native ownership','non-cancellable Escape and root close guard','completion and idle quiet','local data preserved')} | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath $taskResult
} catch {
    [ordered]@{result='failed';cases=$taskCases;error=$_.Exception.Message;stack=$_.ScriptStackTrace} | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath $taskResult
    throw
} finally {
    if($taskControls){foreach($phase in @('count','compress','receive','resolve','release')){Release-Progress $phase}}
    Stop-Rejected
}
