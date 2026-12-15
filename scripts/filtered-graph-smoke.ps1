param([ValidateRange(20000,1000000)][int]$CommitCount=100000)
$ErrorActionPreference='Stop'
$taskRoot=Split-Path -Parent $PSScriptRoot
$taskFixture=Join-Path $taskRoot ('.references\filtered-graph-'+[guid]::NewGuid().ToString('N'))
$taskArtifacts=Join-Path $taskRoot 'artifacts\filtered-graph-smoke'
[IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
$taskResult=Join-Path $taskArtifacts 'result.json'
[ordered]@{result='running';fixture=$taskFixture} | ConvertTo-Json | Set-Content -LiteralPath $taskResult
$taskKnown=(& python (Join-Path $PSScriptRoot 'create-log-sort-benchmark.py') $taskFixture $CommitCount) | ConvertFrom-Json
if($LASTEXITCODE -ne 0){throw 'Cannot create the filtered history fixture.'}
$taskRepo=$taskKnown.repo;$taskData=$taskKnown.data
$taskIndex=[Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index')))
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class FilteredGraphInput {
 [StructLayout(LayoutKind.Sequential)] public struct Point { public int X,Y; }
 [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr w,ref Point point);
 [DllImport("user32.dll")] public static extern IntPtr SendMessageW(IntPtr w,uint message,IntPtr wparam,IntPtr lparam);
 public static void Wheel(IntPtr window,short delta) {
   Point point=new Point { X=700,Y=500 };ClientToScreen(window,ref point);
   SendMessageW(window,0x20A,new IntPtr(unchecked((int)((ushort)delta<<16))),new IntPtr((point.X&0xffff)+(point.Y<<16)));
 }
}
'@
function Last-FilteredHistory([string]$Text='Sort benchmark .*0$') {
    $pattern='HISTORY loaded=(\d+) cached_pages=(\d+) cached_bytes=(\d+) selected_row=\w+ selected_id=\w+ first_cached=(true|false) query="'+[regex]::Escape($Text)+'"'
    $all=[regex]::Matches((Read-RejectedLog),$pattern)
    if(-not $all.Count){return $null}
    $entry=$all[$all.Count-1]
    $state=@{loaded=[int]$entry.Groups[1].Value;pages=[int]$entry.Groups[2].Value;bytes=[int]$entry.Groups[3].Value;first=$entry.Groups[4].Value -eq 'true'}
    if($state.pages -gt 8 -or $state.bytes -gt 4MB){throw 'The filtered history cache exceeded its limit.'}
    return $state
}
function Set-GraphQuery([string]$Text,[string]$Graph) {
    Start-Sleep -Milliseconds 100
    [PushSmokeInput]::Click($taskMain,450,102)
    Start-Sleep -Milliseconds 180
    [PushSmokeInput]::Key($taskMain,65,$false,$true)
    Start-Sleep -Milliseconds 100
    $timer=[Diagnostics.Stopwatch]::StartNew()
    [PushSmokeInput]::Type($taskMain,$Text)
    $pattern='LOG_FILTER text="'+[regex]::Escape($Text)+'" regex=true .*graph='+$Graph+' no_merges=false lanes=1 dotted=200'
    Wait-Rejected {(Read-RejectedLog) -match $pattern}
    $timer.Stop()
    return $timer.ElapsedMilliseconds
}
$taskPreviousHistory=$env:RUSTGIT_HISTORY_DIAGNOSTICS
try {
    $env:RUSTGIT_HISTORY_DIAGNOSTICS='1'
    Start-Rejected 'filtered-graph'
    [PushSmokeInput]::Click($taskMain,592,102)
    Start-Sleep -Milliseconds 180
    [PushSmokeInput]::Keys($taskMain,[int[]]@(13))
    Wait-Rejected {(Read-RejectedLog) -match 'LOG_FILTER text="" regex=true'}
    $taskProcess.Refresh();$beforePrivate=$taskProcess.PrivateMemorySize64;$peakPrivate=$beforePrivate
    [PushSmokeInput]::Click($taskMain,450,102)
    Start-Sleep -Milliseconds 180
    $watch=[Diagnostics.Stopwatch]::StartNew()
    [PushSmokeInput]::Type($taskMain,'Sort benchmark .*0$')
    for($attempt=0;$attempt -lt 1200;$attempt++) {
        if($taskProcess.HasExited){throw 'The filtered history client exited.'}
        $taskProcess.Refresh();$peakPrivate=[math]::Max($peakPrivate,$taskProcess.PrivateMemorySize64)
        if((Read-RejectedLog) -match 'LOG_FILTER text="Sort benchmark \.\*0\$" regex=true .*graph=Date no_merges=false lanes=1 dotted=200'){break}
        if($attempt -eq 1199){throw 'The filtered history exceeded 120 seconds.'}
        Start-Sleep -Milliseconds 100
    }
    $watch.Stop()
    Capture-Rejected '01-sparse-first-page.png' $taskMain
    $loaded=200;$expected=[int][math]::Ceiling($CommitCount/10)
    while($loaded -lt $expected) {
        [FilteredGraphInput]::Wheel($taskMain,-32760)
        Wait-Rejected {$entry=Last-FilteredHistory;$entry -and $entry.loaded -gt $loaded}
        $loaded=(Last-FilteredHistory).loaded
    }
    if((Last-FilteredHistory).first){throw 'The first filtered page did not leave the cache.'}
    [FilteredGraphInput]::Wheel($taskMain,-32760)
    Capture-Rejected '02-sparse-last-page.png' $taskMain
    for($step=0;$step -lt [math]::Ceiling($expected/200)+5;$step++){[FilteredGraphInput]::Wheel($taskMain,32760);Start-Sleep -Milliseconds 30}
    Wait-Rejected {(Last-FilteredHistory).first}
    Capture-Rejected '03-sparse-restored-page.png' $taskMain
    $pagedCache=Last-FilteredHistory
    $warmPage=Set-GraphQuery 'Sort benchmark .*1$' 'Date'
    Capture-Rejected '04-reused-graph.png' $taskMain
    [PushSmokeInput]::Click($taskMain,1143,102)
    Start-Sleep -Milliseconds 250
    [PushSmokeInput]::Keys($taskMain,[int[]]@(40,13))
    Wait-Rejected {(Read-RejectedLog) -match 'LOG_FILTER text="Sort benchmark \.\*1\$" regex=true .*graph=Bek no_merges=false lanes=1 dotted=200'}
    $warmBekPage=Set-GraphQuery 'Sort benchmark .*2$' 'Bek'
    Capture-Rejected '05-reused-bek-order.png' $taskMain
    $cacheLog=Read-RejectedLog
    $graphBuilds=[regex]::Matches($cacheLog,'LOG_GRAPH_CACHE event=build ').Count
    $graphHits=[regex]::Matches($cacheLog,'LOG_GRAPH_CACHE event=hit ').Count
    $bekBuilds=[regex]::Matches($cacheLog,'LOG_GRAPH_ORDER event=build ').Count
    $bekHits=[regex]::Matches($cacheLog,'LOG_GRAPH_ORDER event=hit ').Count
    $mappedBytes=[long]([regex]::Match($cacheLog,'LOG_GRAPH_CACHE event=build nodes=\d+ bytes=(\d+)').Groups[1].Value)
    if($graphBuilds -ne 1 -or $graphHits -ne 3 -or $bekBuilds -ne 1 -or $bekHits -ne 1){throw 'The native filters did not reuse the graph and Bek order.'}
    if((Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $taskKnown.head -or (Test-RejectedGit $taskRepo @('--no-optional-locks','status','--porcelain')) -or [Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index'))) -ne $taskIndex){throw 'Filtering changed its repository.'}
    Start-Sleep -Seconds 3
    $quiet=(Read-RejectedLog).Length;$taskProcess.Refresh();$cpu=$taskProcess.TotalProcessorTime.TotalMilliseconds
    Start-Sleep -Seconds 3
    $taskProcess.Refresh()
    if((Read-RejectedLog).Length -ne $quiet){throw 'The idle filtered client still reads history.'}
    [ordered]@{result='passed';process_id=$taskProcess.Id;fixture=$taskFixture;commits=$CommitCount;visible_commits=$expected;graph_lanes=1;first_page_ms=$watch.ElapsedMilliseconds;warm_date_page_ms=$warmPage;warm_bek_page_ms=$warmBekPage;graph_builds=$graphBuilds;graph_hits=$graphHits;bek_builds=$bekBuilds;bek_hits=$bekHits;mapped_graph_bytes=$mappedBytes;private_before_mib=[math]::Round($beforePrivate/1MB,2);sampled_build_private_peak_mib=[math]::Round($peakPrivate/1MB,2);private_after_idle_mib=[math]::Round($taskProcess.PrivateMemorySize64/1MB,2);working_set_after_idle_mib=[math]::Round($taskProcess.WorkingSet64/1MB,2);idle_cpu_ms=[math]::Round($taskProcess.TotalProcessorTime.TotalMilliseconds-$cpu,2);cache_after_paging=$pagedCache;cache_after_warm=(Last-FilteredHistory 'Sort benchmark .*2$');checks=@('dotted display edges','one lane across hidden commits','all filtered pages','eviction and disk restoration','one shared graph across filters','one shared Bek order','HEAD/index preserved','idle quiet');notes='Main process only. Idle memory follows the final warm query. Peak sampling covers the first build. Git and GPU memory are not included.'} | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath $taskResult
} catch {
    [ordered]@{result='failed';fixture=$taskFixture;error=$_.Exception.Message} | ConvertTo-Json | Set-Content -LiteralPath $taskResult
    throw
} finally {
    $closedPid=if($taskProcess){$taskProcess.Id}else{$null}
    Stop-Rejected
    $env:RUSTGIT_HISTORY_DIAGNOSTICS=$taskPreviousHistory
    if($closedPid) {
        $remaining=@(Get-ChildItem -LiteralPath ([IO.Path]::GetTempPath()) -Filter ('rustgit-sort-'+$closedPid+'-*.cache') -File -ErrorAction SilentlyContinue)
        $remainingHistory=@(Get-ChildItem -LiteralPath ([IO.Path]::GetTempPath()) -Filter ('rustgit-history-'+$closedPid+'-*.cache') -File -ErrorAction SilentlyContinue)
        $closedResult=Get-Content -LiteralPath $taskResult -Raw | ConvertFrom-Json
        $closedResult | Add-Member -NotePropertyName temporary_files_after_close -NotePropertyValue $remaining.Count -Force
        $closedResult | Add-Member -NotePropertyName history_files_after_close -NotePropertyValue $remainingHistory.Count -Force
        if($remaining.Count -or $remainingHistory.Count){$closedResult.result='failed';$closedResult | Add-Member -NotePropertyName error -NotePropertyValue 'The closed client left graph or history cache files.' -Force}
        if($closedResult.result -eq 'passed'){$closedResult.checks += 'sort and history files removed after close'}
        $closedResult | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath $taskResult
        if($remaining.Count -or $remainingHistory.Count){throw 'The closed client left graph or history cache files.'}
    }
}
