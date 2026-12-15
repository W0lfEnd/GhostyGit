$ErrorActionPreference='Stop'
if($env:RUSTGIT_ISOLATED_DESKTOP -ne '1'){
    & (Join-Path $PSScriptRoot 'native-desktop.ps1') -TestScript $PSCommandPath -OutputPath 'artifacts/editor-cache-native-isolated.log'
    if($LASTEXITCODE -ne 0){throw 'The isolated document cache test failed. Read artifacts/editor-cache-native-isolated.log.'}
    return
}
$taskRoot=Split-Path -Parent $PSScriptRoot
$taskRepo=Join-Path $taskRoot ('.references/editor-cache-'+[guid]::NewGuid().ToString('N'))
$taskData=$taskRepo+'-app-data'
$taskArtifacts=Join-Path $taskRoot 'artifacts/editor-cache-smoke'
[IO.Directory]::CreateDirectory($taskArtifacts)|Out-Null
$taskResult=Join-Path $taskArtifacts 'result.json'
[ordered]@{result='running';fixture=$taskRepo}|ConvertTo-Json|Set-Content -LiteralPath $taskResult
& python (Join-Path $PSScriptRoot 'create-fixture.py') $taskRepo
if($LASTEXITCODE -ne 0){throw 'Cannot create the document cache fixture.'}
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')
function Select-CachePath([string]$Path){
    Start-Sleep -Milliseconds 120
    $script:cacheClickToggle=1-$script:cacheClickToggle
    [PushSmokeInput]::Click($taskMain,(160+30*$script:cacheClickToggle),160)
    Start-Sleep -Milliseconds 100
    [PushSmokeInput]::Keys($taskMain,[int[]]@(36))
    Start-Sleep -Milliseconds 100
    for($row=0;$row -lt 20;$row++){
        $selection=[regex]::Matches((Read-RejectedLog),'UI_CHANGE cursor=([^\r\n]+?) selected=')
        if($selection.Count -gt 0 -and $selection[-1].Groups[1].Value -ceq ('Some(File("'+$Path+'"))')){return}
        [PushSmokeInput]::Keys($taskMain,[int[]]@(40))
        Start-Sleep -Milliseconds 60
    }
    throw "Cannot select the cache fixture path: $Path"
}
try {
    $names=@(1..9|ForEach-Object {'cache{0:D2}.txt' -f $_})
    foreach($name in $names){[IO.File]::WriteAllText((Join-Path $taskRepo $name),"before`n")}
    $null=Test-RejectedGit $taskRepo (@('add','--')+$names)
    $null=Test-RejectedGit $taskRepo @('commit','-m','Add cache fixtures')
    $index=[Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index')))
    $head=Test-RejectedGit $taskRepo @('rev-parse','HEAD')
    $line=('cache content '*18)+"`n"
    $body=($line*([int][math]::Ceiling((2MB)/$line.Length))).Substring(0,(2MB)-64)
    Start-Rejected 'editor-cache'
    foreach($name in $names){[IO.File]::WriteAllText((Join-Path $taskRepo $name),$body)}
    Wait-Rejected {(Read-RejectedLog).Contains('"cache09.txt"')}
    for($i=1;$i -le 8;$i++){
        Select-CachePath $names[$i-1]
        [PushSmokeInput]::Keys($taskMain,[int[]]@(115))
        Wait-Rejected {
            $log=Read-RejectedLog
            $log.Contains(('PROJECT file="'+$names[$i-1]+'" bytes='+$body.Length)) -or $log -match "(?m)^EDITOR reopened id=$i\r?$"
        }
        Wait-Rejected {(Read-RejectedLog).Contains("EDITOR_REFRESH unchanged id=$i")}
        Start-Sleep -Milliseconds 80
        [PushSmokeInput]::Key($taskMain,35,$false,$true)
        [PushSmokeInput]::Type($taskMain,'x')
        Wait-Rejected {(Read-RejectedLog).Contains("EDITOR changed id=$i dirty=true")}
        [PushSmokeInput]::Key($taskMain,115,$false,$true)
        Wait-Rejected {(Read-RejectedLog).Contains("EDITOR cached id=$i dirty=true")}
        if((Read-RejectedText (Join-Path $taskRepo $names[$i-1])) -cne $body){throw 'Closing a large draft wrote it prematurely.'}
    }
    Capture-Rejected '01-eight-closed-large-drafts.png' $taskMain
    $taskProcess.Refresh()
    $before=[ordered]@{working_bytes=$taskProcess.WorkingSet64;private_bytes=$taskProcess.PrivateMemorySize64;peak_working_bytes=$taskProcess.PeakWorkingSet64}
    Select-CachePath $names[8]
    [PushSmokeInput]::Keys($taskMain,[int[]]@(115))
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR_REFRESH unchanged id=9')}
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR saved id=8 dirty=false')}
    if(-not (Read-RejectedLog).Contains('EDITOR evicted id=1')){throw 'The ninth file did not release a saved closed document.'}
    for($i=0;$i -lt 8;$i++){
        if((Read-RejectedText (Join-Path $taskRepo $names[$i])) -cne ($body+'x')){throw "Cache pressure lost the draft: $($names[$i])"}
    }
    [PushSmokeInput]::Key($taskMain,115,$false,$true)
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR cached id=9 dirty=false')}
    $gutterPattern='EDITOR_GUTTER [^\r\n]*first_row=(\d+) [^\r\n]*rows=(\d+)'
    $gutterCount=[regex]::Matches((Read-RejectedLog),$gutterPattern).Count
    $reopenAt=(Read-RejectedLog).Length
    Select-CachePath $names[1]
    [PushSmokeInput]::Keys($taskMain,[int[]]@(115))
    Wait-Rejected {(Read-RejectedLog).Substring($reopenAt) -match 'EDITOR (?:reopened id=2|restored evicted id=\d+ path="cache02\.txt")'}
    $restored=[regex]::Match((Read-RejectedLog).Substring($reopenAt),'EDITOR restored evicted id=(\d+) path="cache02\.txt"')
    $restoredId=if($restored.Success){[int]$restored.Groups[1].Value}else{2}
    Wait-Rejected {$gutters=[regex]::Matches((Read-RejectedLog),$gutterPattern);$gutters.Count -gt $gutterCount -and [int]$gutters[-1].Groups[1].Value -gt 8000 -and [int]$gutters[-1].Groups[2].Value -gt 8000}
    [PushSmokeInput]::Key($taskMain,83,$false,$true)
    Wait-Rejected {(Read-RejectedLog).Contains("EDITOR_STATE id=$restoredId caret=$($body.Length+1) selection=$($body.Length+1)..$($body.Length+1)")}
    $usage=[regex]::Matches((Read-RejectedLog),'EDITOR cached id=\d+ dirty=(?:true|false) cached=\d+ bytes=(\d+)')
    if(@($usage|Where-Object {[int64]$_.Groups[1].Value -gt 16MB}).Count){throw 'The document text budget exceeded 16 MiB.'}
    $capacity=[regex]::Matches((Read-RejectedLog),'EDITOR cached [^\r\n]*capacity_bytes=(\d+)')
    if(-not $capacity.Count -or @($capacity|Where-Object {[int64]$_.Groups[1].Value -gt 16MB}).Count){throw 'Closed documents retained excess text capacity.'}
    Capture-Rejected '02-cache-pressure-preserves-documents.png' $taskMain
    Start-Sleep -Seconds 2
    $taskProcess.Refresh()
    $after=[ordered]@{working_bytes=$taskProcess.WorkingSet64;private_bytes=$taskProcess.PrivateMemorySize64;peak_working_bytes=$taskProcess.PeakWorkingSet64}
    if([Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index'))) -ne $index -or (Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $head){throw 'Cache pressure changed HEAD or the index.'}
    [void][PushSmokeInput]::SendMessageW($taskMain,0x10,[IntPtr]::Zero,[IntPtr]::Zero)
    if(-not $taskProcess.WaitForExit(5000) -or $taskProcess.ExitCode -ne 0){throw 'The document cache fixture did not close normally.'}
    [ordered]@{result='passed';fixture=$taskRepo;files=9;bytes_per_file=$body.Length;eight_closed_drafts_retained=$true;pressure_saves_before_eviction=$true;cached_caret_restored=$true;cached_scroll_restored=$true;text_budget_bytes=16MB;index_head_preserved=$true;main_process_memory_before=$before;main_process_memory_after=$after}|ConvertTo-Json -Depth 4|Tee-Object -FilePath $taskResult
} catch {
    if($taskProcess -and -not $taskProcess.HasExited){Capture-Rejected 'failure.png' $taskMain}
    [ordered]@{result='failed';fixture=$taskRepo;error=$_.Exception.Message}|ConvertTo-Json|Set-Content -LiteralPath $taskResult
    throw
} finally { Stop-Rejected }
