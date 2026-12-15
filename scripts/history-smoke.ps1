param([ValidateRange(2000, 100000)] [int] $CommitCount = 6000)

$ErrorActionPreference = 'Stop'
$taskRoot = Split-Path -Parent $PSScriptRoot
$taskFixture = Join-Path $taskRoot ('.references\history-smoke-' + [guid]::NewGuid().ToString('N'))
$taskArtifacts = Join-Path $taskRoot 'artifacts\history-smoke'
[System.IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
$taskResultPath = Join-Path $taskArtifacts 'result.json'
[ordered]@{ result = 'running'; fixture = $taskFixture } | ConvertTo-Json | Set-Content -LiteralPath $taskResultPath
& python (Join-Path $PSScriptRoot 'create-history-fixture.py') $taskFixture $CommitCount
if ($LASTEXITCODE -ne 0) { throw 'Cannot create the isolated history fixture.' }
$taskHead = & git -C $taskFixture rev-parse HEAD
$taskOldest = & git -C $taskFixture rev-list --max-parents=0 HEAD

Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class HistorySmokeInput {
    [StructLayout(LayoutKind.Sequential)] public struct Point { public int X, Y; }
    [DllImport("user32.dll", EntryPoint="SendMessageW", CharSet=CharSet.Unicode)] public static extern IntPtr SendMessage(IntPtr w,uint m,IntPtr p,IntPtr l);
    [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr w, ref Point p);
    public static void Click(IntPtr w,int x,int y) {
        IntPtr p=new IntPtr(x+(y<<16));
        SendMessage(w,0x200,IntPtr.Zero,p); SendMessage(w,0x201,new IntPtr(1),p); SendMessage(w,0x202,IntPtr.Zero,p);
    }
    public static void Wheel(IntPtr w,short delta) {
        Point p=new Point { X=700,Y=500 }; ClientToScreen(w,ref p);
        SendMessage(w,0x20A,new IntPtr(unchecked((int)((ushort)delta<<16))),new IntPtr((p.X&0xffff)+(p.Y<<16)));
    }
    public static void Type(IntPtr w,string text) { foreach(char c in text) SendMessage(w,0x102,new IntPtr(c),IntPtr.Zero); }
    public static void ClearSearch(IntPtr w,int length) {
        SendMessage(w,0x100,new IntPtr(36),new IntPtr(0x01470001));
        SendMessage(w,0x101,new IntPtr(36),new IntPtr(unchecked((int)0xC1470001)));
        for(int i=0;i<length;i++) {
            SendMessage(w,0x100,new IntPtr(46),new IntPtr(0x01530001));
            SendMessage(w,0x101,new IntPtr(46),new IntPtr(unchecked((int)0xC1530001)));
        }
    }
}
'@

$taskLog = Join-Path $taskArtifacts 'events.log'
$taskInfo = New-Object System.Diagnostics.ProcessStartInfo
$taskInfo.FileName = Join-Path $taskRoot 'target\release\ghostygit.exe'
$taskInfo.ArgumentList.Add($taskFixture)
$taskInfo.Environment['RUSTGIT_HISTORY_DIAGNOSTICS'] = '1'
$taskInfo.Environment['RUSTGIT_DATA_DIR'] = $taskFixture + '-app-data'
$taskInfo.UseShellExecute = $false
$taskInfo.RedirectStandardError = $true
$taskProcess = [System.Diagnostics.Process]::Start($taskInfo)
$taskLogStream = [System.IO.FileStream]::new($taskLog, [System.IO.FileMode]::Create, [System.IO.FileAccess]::Write, [System.IO.FileShare]::ReadWrite, 1, $true)
$taskCopy = $taskProcess.StandardError.BaseStream.CopyToAsync($taskLogStream)
$taskPeakWorking = 0L
$taskPeakPrivate = 0L

function Read-HistoryRecord {
    $taskReader = [System.IO.StreamReader]::new([System.IO.File]::Open($taskLog, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::ReadWrite))
    try { $taskContent = $taskReader.ReadToEnd() } finally { $taskReader.Dispose() }
    $taskMatches = [regex]::Matches($taskContent, 'HISTORY loaded=(\d+) cached_pages=(\d+) cached_bytes=(\d+) selected_row=(\w+) selected_id=(\w+) first_cached=(true|false) query=(.*)')
    if ($taskMatches.Count -eq 0) { return $null }
    $taskMatch = $taskMatches[$taskMatches.Count - 1]
    $taskRecord = [pscustomobject]@{
        loaded = [int]$taskMatch.Groups[1].Value
        pages = [int]$taskMatch.Groups[2].Value
        bytes = [int]$taskMatch.Groups[3].Value
        selected = $taskMatch.Groups[5].Value
        first = $taskMatch.Groups[6].Value -eq 'true'
        query = $taskMatch.Groups[7].Value.Trim()
    }
    if ($taskRecord.pages -gt 8 -or $taskRecord.bytes -gt 4MB) { throw 'The history cache exceeded its memory limit.' }
    return $taskRecord
}

function Wait-HistoryRecord([scriptblock] $Condition) {
    for ($taskAttempt = 0; $taskAttempt -lt 150; $taskAttempt++) {
        $taskProcess.Refresh()
        if ($taskProcess.HasExited) { throw 'The Git client exited during the history test.' }
        $script:taskPeakWorking = [math]::Max($script:taskPeakWorking, $taskProcess.WorkingSet64)
        $script:taskPeakPrivate = [math]::Max($script:taskPeakPrivate, $taskProcess.PrivateMemorySize64)
        $taskRecord = Read-HistoryRecord
        if ($taskRecord -and (& $Condition $taskRecord)) { return $taskRecord }
        Start-Sleep -Milliseconds 100
    }
    throw ('History did not reach the expected state. Last state: ' + ($taskRecord | ConvertTo-Json -Compress))
}

try {
    $null = Wait-HistoryRecord { param($r) $r.loaded -eq 200 }
    $taskHandle = $taskProcess.MainWindowHandle
    [HistorySmokeInput]::Click($taskHandle,600,134)
    $null = Wait-HistoryRecord { param($r) $r.selected -eq $taskHead }
    $taskProcess.Refresh()
    $taskInitialPrivate = $taskProcess.PrivateMemorySize64
    & (Join-Path $PSScriptRoot 'capture-window.ps1') -ProcessId $taskProcess.Id -OutputPath (Join-Path $taskArtifacts '01-first-page.png')
    $taskLoaded = 200
    while ($taskLoaded -lt $CommitCount) {
        [HistorySmokeInput]::Wheel($taskHandle,-32760)
        $taskRecord = Wait-HistoryRecord { param($r) $r.loaded -gt $taskLoaded }
        $taskLoaded = $taskRecord.loaded
    }
    if ($taskRecord.first) { throw 'The old page was not evicted during the history test.' }
    if ($taskRecord.selected -ne $taskHead) { throw 'The selected commit changed when its page was evicted.' }
    & (Join-Path $PSScriptRoot 'capture-window.ps1') -ProcessId $taskProcess.Id -OutputPath (Join-Path $taskArtifacts '02-old-history.png')
    for ($taskStep = 0; $taskStep -lt 20; $taskStep++) { [HistorySmokeInput]::Wheel($taskHandle,32760); Start-Sleep -Milliseconds 30 }
    $taskRestored = Wait-HistoryRecord { param($r) $r.loaded -eq $CommitCount -and $r.first }
    & (Join-Path $PSScriptRoot 'capture-window.ps1') -ProcessId $taskProcess.Id -OutputPath (Join-Path $taskArtifacts '03-restored-page.png')
    [HistorySmokeInput]::Click($taskHandle,450,102)
    Start-Sleep -Milliseconds 150
    [HistorySmokeInput]::Type($taskHandle,'Oldest history marker')
    $null = Wait-HistoryRecord { param($r) $r.loaded -eq 1 -and $r.query -eq '"Oldest history marker"' }
    [HistorySmokeInput]::Click($taskHandle,600,134)
    $null = Wait-HistoryRecord { param($r) $r.selected -eq $taskOldest }
    & (Join-Path $PSScriptRoot 'capture-window.ps1') -ProcessId $taskProcess.Id -OutputPath (Join-Path $taskArtifacts '04-search-oldest.png')
    [HistorySmokeInput]::Click($taskHandle,450,102)
    Start-Sleep -Milliseconds 150
    [HistorySmokeInput]::ClearSearch($taskHandle,'Oldest history marker'.Length)
    $null = Wait-HistoryRecord { param($r) $r.loaded -eq 200 -and $r.query -eq '""' }
    [ordered]@{
        result = 'passed'
        fixture = $taskFixture
        commits_scrolled = $CommitCount
        restored_page_loaded_count = $taskRestored.loaded
        max_cache_pages = 8
        cache_limit_bytes = 4MB
        initial_private_mib = [math]::Round($taskInitialPrivate / 1MB,2)
        peak_working_set_mib = [math]::Round($taskPeakWorking / 1MB,2)
        peak_private_mib = [math]::Round($taskPeakPrivate / 1MB,2)
        oldest_commit_found = $taskOldest
    } | ConvertTo-Json | Tee-Object -FilePath $taskResultPath
} catch {
    [ordered]@{ result = 'failed'; fixture = $taskFixture; error = $_.Exception.Message } | ConvertTo-Json | Set-Content -LiteralPath $taskResultPath
    throw
} finally {
    $taskProcess.Refresh()
    if (-not $taskProcess.HasExited) { [void]$taskProcess.CloseMainWindow() }
    if ($taskProcess.WaitForExit(5000)) { $null = $taskCopy.GetAwaiter().GetResult(); $taskLogStream.Dispose() }
}
