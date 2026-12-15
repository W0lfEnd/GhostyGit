$ErrorActionPreference='Stop'
$taskRoot=Split-Path -Parent $PSScriptRoot
$taskFixture=Join-Path $taskRoot ('.references\comparison-watch-' + [guid]::NewGuid().ToString('N'))
$taskArtifacts=Join-Path $taskRoot 'artifacts\comparison-watch-smoke'
[IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
$taskResult=Join-Path $taskArtifacts 'result.json'
if(Test-Path -LiteralPath $taskResult){Remove-Item -LiteralPath $taskResult}
$taskMenu=(& python (Join-Path $PSScriptRoot 'create-menu-fixture.py') $taskFixture --all-refs) | ConvertFrom-Json
if($LASTEXITCODE -ne 0){throw 'Cannot create the comparison watcher fixture.'}
$taskRepo=$taskMenu.repo
$taskData=$taskMenu.data
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')
$taskFile=Join-Path $taskRepo 'compare.txt'
$taskLines=@(1..200 | ForEach-Object { 'Line {0:d3}' -f $_ })
function Write-Comparison([string]$Marker) {
    $lines=$taskLines.Clone()
    $lines[159]=$Marker
    [IO.File]::WriteAllText($taskFile,($lines -join "`n")+"`n")
}
[IO.File]::WriteAllText($taskFile,($taskLines -join "`n")+"`n")
$null=Test-RejectedGit $taskRepo @('add','--','compare.txt')
$null=Test-RejectedGit $taskRepo @('commit','-m','Watch comparison base')
$null=Test-RejectedGit $taskRepo @('switch','-c','watch-feature')
$taskSourceLines=$taskLines.Clone()
$taskSourceLines[0]='Reference first'
$taskSourceLines[79]='Reference middle'
$taskSourceLines[159]='Reference last'
[IO.File]::WriteAllText($taskFile,($taskSourceLines -join "`n")+"`n")
$null=Test-RejectedGit $taskRepo @('add','--','compare.txt')
$null=Test-RejectedGit $taskRepo @('commit','-m','Watch comparison source')
$taskSource=Test-RejectedGit $taskRepo @('rev-parse','HEAD')
$null=Test-RejectedGit $taskRepo @('switch','main')
$taskHead=Test-RejectedGit $taskRepo @('rev-parse','HEAD')
$taskIndex=[Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index')))
$taskObjects=Test-RejectedGit $taskRepo @('count-objects','-v')
function Event-Count([string]$Pattern) { return [regex]::Matches((Read-RejectedLog),$Pattern).Count }
function Last-Refresh { return ([regex]::Matches((Read-RejectedLog),'COMPARISON_REFRESH [^\r\n]*') | Select-Object -Last 1).Value }
function Last-Patch { return ([regex]::Matches((Read-RejectedLog),'COMPARISON_PATCH [^\r\n]*') | Select-Object -Last 1).Value }
function Select-LogTab {
    $tabs=[regex]::Matches((Read-RejectedLog),'EDITOR_TAB id=0 x=([\d.]+) y=([\d.]+) width=([\d.]+) height=([\d.]+)')
    if(-not $tabs.Count){throw 'The Log tab bounds are unavailable.'}
    $tab=$tabs[-1]
    $x=[int]([double]$tab.Groups[1].Value+[double]$tab.Groups[3].Value/2)
    $y=[int]([double]$tab.Groups[2].Value+[double]$tab.Groups[4].Value/2)
    [PushSmokeInput]::Click($taskMain,$x,$y)
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR active=0 ')}
}
function Write-And-Wait([string]$Marker) {
    $before=Event-Count 'COMPARISON_REFRESH changed=true'
    Write-Comparison $Marker
    Wait-Rejected { (Event-Count 'COMPARISON_REFRESH changed=true') -gt $before -and (Last-Patch).Contains($Marker) }
}
function Open-WatchComparison {
    $before=Event-Count 'COMPARISON source='
    $beforeReady=Event-Count 'BRANCH_ACTIONS_READY index=\d+ focused=true'
    [PushSmokeInput]::Click($taskMain,355,20)
    Start-Sleep -Milliseconds 200
    [PushSmokeInput]::Key($taskMain,65,$false,$true)
    [PushSmokeInput]::Type($taskMain,'watch-feature')
    Start-Sleep -Milliseconds 200
    [PushSmokeInput]::Keys($taskMain,[int[]]@(36,13))
    Wait-Rejected { (Event-Count 'BRANCH_ACTIONS_READY index=\d+ focused=true') -gt $beforeReady }
    [PushSmokeInput]::Keys($taskMain,[int[]]@(36,40,40,40,13))
    Wait-Rejected { (Event-Count 'COMPARISON source=') -gt $before }
    Start-Sleep -Milliseconds 200
    [PushSmokeInput]::Keys($taskMain,[int[]]@(35))
    Wait-Rejected { (Read-RejectedLog).Contains('path=Some("compare.txt") error=false status="3 differences"') }
    Start-Sleep -Milliseconds 200
}
function No-PreviewReads([scriptblock]$Action) {
    Start-Sleep -Milliseconds 650
    $beforeRefresh=Event-Count 'COMPARISON_REFRESH '
    $beforePatch=Event-Count 'COMPARISON_PATCH '
    & $Action
    Start-Sleep -Milliseconds 1000
    if((Event-Count 'COMPARISON_REFRESH ') -ne $beforeRefresh -or (Event-Count 'COMPARISON_PATCH ') -ne $beforePatch){throw 'An unrelated event read the comparison preview.'}
}
try {
    Start-Rejected 'comparison-watch'
    Open-WatchComparison
    $snapshots=Event-Count 'STATE kind=Snapshot'
    [PushSmokeInput]::Key($taskMain,68,$false,$true)
    Start-Sleep -Milliseconds 200
    [PushSmokeInput]::Keys($taskMain,[int[]]@(118,118))
    Start-Sleep -Milliseconds 200
    Capture-Rejected '01-scrolled-before-edit.png' $taskMain
    Write-And-Wait 'Working external one'
    if((Last-Refresh) -notmatch 'difference=2 owner=Some\(\(true, true, true, false\)\)' -or (Last-Refresh) -match 'y: 0px'){throw ('The refresh lost the difference or scroll position: '+(Last-Refresh))}
    Capture-Rejected '02-updated-scroll-kept.png' $taskMain
    [PushSmokeInput]::Keys($taskMain,[int[]]@(27))
    Wait-Rejected { (Read-RejectedLog).Contains('COMPARISON_ACTION name=escape-editor tree=false diff=true') }
    Start-Sleep -Milliseconds 200
    [PushSmokeInput]::Keys($taskMain,[int[]]@(27))
    Start-Sleep -Milliseconds 200
    No-PreviewReads { [IO.File]::WriteAllText((Join-Path $taskRepo 'unrelated.txt'),"unrelated`n") }
    No-PreviewReads { [IO.File]::SetLastWriteTimeUtc((Join-Path $taskRepo '.git/index'),[DateTime]::UtcNow) }
    $beforePatch=Event-Count 'COMPARISON_PATCH '
    $beforeUnchanged=Event-Count 'COMPARISON_REFRESH changed=false'
    Write-Comparison 'Working external one'
    Wait-Rejected { (Event-Count 'COMPARISON_REFRESH changed=false') -gt $beforeUnchanged }
    if((Event-Count 'COMPARISON_PATCH ') -ne $beforePatch){throw 'Unchanged content rebuilt the diff.'}
    Select-LogTab
    Write-And-Wait 'Working while Log is open'
    if((Last-Refresh) -notmatch 'owner=Some\(\(false, true, true, false\)\)'){throw 'The background refresh selected the diff tab.'}
    Capture-Rejected '03-log-tab-kept.png' $taskMain
    [PushSmokeInput]::Click($taskMain,355,20)
    Start-Sleep -Milliseconds 200
    Write-And-Wait 'Working while menu is open'
    if((Last-Refresh) -notmatch 'owner=Some\(\(false, true, true, true\)\)'){throw 'The refresh closed the branch menu.'}
    [PushSmokeInput]::Key($taskMain,65,$false,$true)
    [PushSmokeInput]::Type($taskMain,'watch-feature')
    Capture-Rejected '04-menu-focus-kept.png' $taskMain
    [PushSmokeInput]::Keys($taskMain,[int[]]@(27))
    Start-Sleep -Milliseconds 200
    [PushSmokeInput]::Click($taskMain,540,65)
    Start-Sleep -Milliseconds 200
    [PushSmokeInput]::Click($taskMain,120,155)
    Wait-Rejected { (Read-RejectedLog).Contains('COMPARISON_DIFF swapped=true path=Some("compare.txt") error=false') }
    Write-And-Wait 'Working swapped live'
    if((Last-Patch) -notmatch '\+Working swapped live'){throw 'The swapped preview used the wrong side.'}
    Capture-Rejected '05-swapped-live.png' $taskMain
    $beforeErrors=Event-Count 'COMPARISON_DIFF [^\r\n]*error=true'
    [IO.File]::Delete($taskFile)
    Wait-Rejected { (Event-Count 'COMPARISON_DIFF [^\r\n]*error=true') -gt $beforeErrors }
    Capture-Rejected '06-missing-file-error.png' $taskMain
    Write-And-Wait 'Working recreated'
    Capture-Rejected '07-recreated-recovered.png' $taskMain
    if((Event-Count 'STATE kind=Snapshot') -ne $snapshots){throw 'A working file edit reset the history.'}
    No-PreviewReads { $null=Test-RejectedGit $taskRepo @('update-ref','refs/heads/watch-feature',$taskHead) }
    Write-And-Wait 'Working pinned source'
    if(-not (Last-Patch).Contains('-Reference last') -or (Event-Count 'COMPARISON source=') -ne 1){throw 'The refresh moved the pinned source revision.'}
    # Rapid writes must settle on the last content.
    for($i=0;$i -lt 30;$i++){Write-Comparison "Working burst $i"}
    Wait-Rejected { (Last-Patch).Contains('+Working burst 29') }
    Start-Sleep -Milliseconds 700
    $beforeFocus=Event-Count 'COMPARISON_TAB active=true'
    [PushSmokeInput]::Click($taskMain,540,65)
    Wait-Rejected { (Event-Count 'COMPARISON_TAB active=true') -gt $beforeFocus }
    Start-Sleep -Milliseconds 200
    [PushSmokeInput]::Key($taskMain,115,$false,$true)
    Wait-Rejected { (Read-RejectedLog).Contains('COMPARISON_EDITOR closed') }
    No-PreviewReads { Write-Comparison 'Working after preview close' }
    Capture-Rejected '08-closed-preview-kept-closed.png' $taskMain
    [PushSmokeInput]::Keys($taskMain,[int[]]@(35,13))
    Wait-Rejected { (Last-Patch).Contains('+Working after preview close') }
    Capture-Rejected '09-reopened-current-content.png' $taskMain
    if((Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $taskHead -or [Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index'))) -ne $taskIndex -or (Test-RejectedGit $taskRepo @('count-objects','-v')) -ne $taskObjects){throw 'The preview changed HEAD, the index, or Git objects.'}
    Start-Sleep -Milliseconds 700
    $idle=Read-RejectedLog
    Start-Sleep -Milliseconds 1600
    if((Read-RejectedLog) -ne $idle){throw 'The idle comparison continued to read Git.'}
    $taskProcess.Refresh()
    [ordered]@{result='passed';fixture=$taskFixture;source_revision=$taskSource;external_edit=$true;scroll_and_difference_kept=$true;unchanged_content_skipped=$true;unrelated_events_skipped=$true;log_and_menu_kept=$true;swapped_update=$true;missing_file_recovered=$true;source_pinned=$true;burst_settled=$true;closed_preview_kept_closed=$true;git_data_unchanged=$true;idle_refresh_loop=$false;working_set_mib=[math]::Round($taskProcess.WorkingSet64/1MB,2);private_memory_mib=[math]::Round($taskProcess.PrivateMemorySize64/1MB,2)} | ConvertTo-Json | Tee-Object -FilePath $taskResult
} catch {
    if($taskProcess -and -not $taskProcess.HasExited){Capture-Rejected 'failure.png' $taskMain}
    [ordered]@{result='failed';fixture=$taskFixture;error=$_.Exception.Message} | ConvertTo-Json | Set-Content -LiteralPath $taskResult
    throw
} finally { Stop-Rejected }
