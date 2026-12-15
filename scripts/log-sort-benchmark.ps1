param([int]$CommitCount=100000)
$ErrorActionPreference='Stop'
$taskRoot=Split-Path -Parent $PSScriptRoot
$taskFixture=Join-Path $taskRoot ('.references\sort-benchmark-'+[guid]::NewGuid().ToString('N'))
$taskArtifacts=Join-Path $taskRoot 'artifacts\log-sort-benchmark'
[IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
$taskResult=Join-Path $taskArtifacts 'result.json'
[ordered]@{result='running';fixture=$taskFixture;commits=$CommitCount} | ConvertTo-Json | Set-Content -LiteralPath $taskResult
$taskKnown=(& python (Join-Path $PSScriptRoot 'create-log-sort-benchmark.py') $taskFixture $CommitCount) | ConvertFrom-Json
if($LASTEXITCODE -ne 0){throw 'Cannot create the sorting benchmark.'}
$taskRepo=$taskKnown.repo;$taskData=$taskKnown.data
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')
try {
    Start-Rejected 'sort-benchmark'
    $taskProcess.Refresh()
    $beforePrivate=$taskProcess.PrivateMemorySize64
    [PushSmokeInput]::Click($taskMain,1143,102)
    Start-Sleep -Milliseconds 250
    $watch=[Diagnostics.Stopwatch]::StartNew()
    [PushSmokeInput]::Keys($taskMain,[int[]]@(40,13))
    $peakPrivate=$beforePrivate
    for($attempt=0;$attempt -lt 1200;$attempt++) {
        if($taskProcess.HasExited){throw 'The sorting benchmark client exited.'}
        $taskProcess.Refresh()
        $peakPrivate=[math]::Max($peakPrivate,$taskProcess.PrivateMemorySize64)
        if((Read-RejectedLog) -match 'LOG_FILTER .*graph=Bek no_merges=false'){break}
        if($attempt -eq 1199){throw 'The sorting benchmark exceeded 120 seconds.'}
        Start-Sleep -Milliseconds 100
    }
    $watch.Stop()
    if((Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $taskKnown.head -or (Test-RejectedGit $taskRepo @('--no-optional-locks','status','--porcelain'))){throw 'The sorting benchmark changed its repository.'}
    Capture-Rejected 'bek-first-page.png' $taskMain
    Start-Sleep -Seconds 3
    $quiet=(Read-RejectedLog).Length
    Start-Sleep -Seconds 5
    if((Read-RejectedLog).Length -ne $quiet){throw 'The sorting benchmark still reads while idle.'}
    $taskProcess.Refresh()
    [ordered]@{result='passed';fixture=$taskFixture;commits=$CommitCount;history='linear';first_bek_page_ms=$watch.ElapsedMilliseconds;private_before_mib=[math]::Round($beforePrivate/1MB,2);sampled_private_peak_mib=[math]::Round($peakPrivate/1MB,2);private_after_idle_mib=[math]::Round($taskProcess.PrivateMemorySize64/1MB,2);working_set_after_idle_mib=[math]::Round($taskProcess.WorkingSet64/1MB,2);process_lifetime_peak_working_set_mib=[math]::Round($taskProcess.PeakWorkingSet64/1MB,2);private_sample_interval_ms=100;notes='Main process only. GPU and Git subprocess memory are not included.'} | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath $taskResult
} catch {
    [ordered]@{result='failed';fixture=$taskFixture;commits=$CommitCount;error=$_.Exception.Message} | ConvertTo-Json | Set-Content -LiteralPath $taskResult
    throw
} finally {Stop-Rejected}
