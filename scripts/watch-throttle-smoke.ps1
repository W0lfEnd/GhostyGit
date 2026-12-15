$ErrorActionPreference='Stop'
if($env:RUSTGIT_ISOLATED_DESKTOP -ne '1'){
    & (Join-Path $PSScriptRoot 'native-desktop.ps1') -TestScript $PSCommandPath -OutputPath 'artifacts/watch-throttle-native.log'
    if($LASTEXITCODE -ne 0){throw 'The native watch throttle test failed.'}
    return
}

$taskRoot=Split-Path -Parent $PSScriptRoot
$taskRepo=Join-Path $taskRoot ('.references/watch-throttle-'+[guid]::NewGuid().ToString('N'))
$taskData=$taskRepo+'-app-data'
$taskArtifacts=Join-Path $taskRoot 'artifacts/watch-throttle-smoke'
[IO.Directory]::CreateDirectory($taskArtifacts)|Out-Null
& python (Join-Path $PSScriptRoot 'create-fixture.py') $taskRepo
if($LASTEXITCODE -ne 0){throw 'Cannot create the watch throttle fixture.'}
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class WatchWindow {
    [DllImport("user32.dll")] public static extern bool ShowWindowAsync(IntPtr window, int command);
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr window);
    [DllImport("user32.dll")] public static extern bool IsZoomed(IntPtr window);
}
'@

function Count-Events([string]$Pattern){ [regex]::Matches((Read-RejectedLog),$Pattern).Count }

try {
    Start-Rejected 'watch-throttle' -FileLog
    [PushSmokeInput]::Click($taskMain,19,103)
    Wait-Rejected {(Read-RejectedLog).Contains('PROJECT_ROW index=1 path="src"')}
    $row=[regex]::Matches((Read-RejectedLog),'PROJECT_ROW index=1 path="src" directory=true expanded=false x=([\d.]+) y=([\d.]+)')[-1]
    [PushSmokeInput]::Click($taskMain,([int]$row.Groups[1].Value+40),([int]$row.Groups[2].Value+12))
    Wait-Rejected {(Read-RejectedLog).Contains('PROJECT directory="src"')}

    $ignored=Join-Path $taskRepo 'target'
    [IO.Directory]::CreateDirectory($ignored)|Out-Null
    Start-Sleep -Milliseconds 1800
    $status=Count-Events '(?m)^STATE kind=Status '
    $reads=Count-Events '(?m)^PROJECT directory='
    $taskProcess.Refresh()
    $cpu=$taskProcess.TotalProcessorTime.TotalMilliseconds
    for($i=0;$i -lt 80;$i++){
        [IO.File]::WriteAllText((Join-Path $ignored 'ignored-build-output.txt'),"generation $i")
        Start-Sleep -Milliseconds 100
    }
    Start-Sleep -Milliseconds 1200
    $taskProcess.Refresh()
    $cpu=[math]::Round($taskProcess.TotalProcessorTime.TotalMilliseconds-$cpu,2)
    $refreshes=(Count-Events '(?m)^STATE kind=Status ')-$status
    $folderReads=(Count-Events '(?m)^PROJECT directory=')-$reads
    if($refreshes -lt 2 -or $refreshes -gt 4 -or $folderReads -gt 2){throw "Unexpected burst refresh counts. Status $refreshes, directory reads $folderReads."}

    $status=Count-Events '(?m)^STATE kind=Status '
    $reads=Count-Events '(?m)^PROJECT directory='
    $sourcePath=Join-Path $taskRepo 'src/main.rs'
    [IO.File]::AppendAllText($sourcePath,"`n// external content edit`n")
    Wait-Rejected { (Count-Events '(?m)^STATE kind=Status ') -gt $status }
    Start-Sleep -Milliseconds 400
    if((Count-Events '(?m)^PROJECT directory=') -ne $reads){throw 'A content edit reloaded the Project tree.'}

    $sourceReads=Count-Events '(?m)^PROJECT directory="src"'
    [IO.File]::WriteAllText((Join-Path $taskRepo 'src/watch-new.txt'),'new file')
    Wait-Rejected { (Count-Events '(?m)^PROJECT directory="src"') -gt $sourceReads -and (Read-RejectedLog).Contains('path="src\\watch-new.txt"') }

    $status=Count-Events '(?m)^STATE kind=Status '
    [IO.File]::WriteAllText((Join-Path $taskRepo 'final-watch-change.txt'),'final')
    Wait-Rejected { (Count-Events '(?m)^STATE kind=Status ') -gt $status -and (Read-RejectedLog) -match 'STATE kind=Status .*final-watch-change\.txt' }
    Start-Sleep -Milliseconds 400
    $restored=Count-Events '(?m)^AUTO_REFRESH restored=true '
    $snapshots=Count-Events '(?m)^STATE kind=Snapshot '
    [void][WatchWindow]::ShowWindowAsync($taskMain,6)
    Wait-Rejected {[WatchWindow]::IsIconic($taskMain)}
    [void][WatchWindow]::ShowWindowAsync($taskMain,9)
    Wait-Rejected {(Count-Events '(?m)^AUTO_REFRESH restored=true ') -eq ($restored+1) -and (Count-Events '(?m)^STATE kind=Snapshot ') -gt $snapshots}
    Start-Sleep -Milliseconds 320
    $snapshots=Count-Events '(?m)^STATE kind=Snapshot '
    [void][WatchWindow]::ShowWindowAsync($taskMain,3)
    Wait-Rejected {[WatchWindow]::IsZoomed($taskMain) -and (Count-Events '(?m)^AUTO_REFRESH restored=true ') -eq ($restored+2) -and (Count-Events '(?m)^STATE kind=Snapshot ') -gt $snapshots}
    [void][WatchWindow]::ShowWindowAsync($taskMain,9)
    Start-Sleep -Milliseconds 650
    if((Count-Events '(?m)^AUTO_REFRESH restored=true ') -ne ($restored+2)){throw 'Returning to normal size triggered another refresh.'}

    $snapshots=Count-Events '(?m)^STATE kind=Snapshot '
    [PushSmokeInput]::ControlAltKey($taskMain,89)
    Wait-Rejected {(Count-Events '(?m)^STATE kind=Snapshot ') -gt $snapshots}
    $null=Test-RejectedGit $taskRepo @('switch','-c','watch-throttle-branch')
    Wait-Rejected {(Read-RejectedLog).Contains('STATE kind=Snapshot branch="watch-throttle-branch"')}
    Start-Sleep -Milliseconds 800
    $automatic=Count-Events '(?m)^AUTO_REFRESH '
    Start-Sleep -Seconds 4
    if((Count-Events '(?m)^AUTO_REFRESH ') -ne $automatic){throw 'The watcher refreshed again without a file change.'}

    [ordered]@{result='passed';fixture=$taskRepo;status_refreshes=$refreshes;project_folder_reads=$folderReads;main_cpu_ms=$cpu;content_edit_folder_reads=0;external_create_updates_project=$true;last_change_delivered=$true;restore_refresh=$true;maximize_refresh=$true;no_duplicate_restore=$true;manual_refresh=$true;external_branch_refresh=$true;idle_refreshes=0} |
        ConvertTo-Json | Tee-Object -FilePath (Join-Path $taskArtifacts 'result.json')
} finally { Stop-Rejected }
