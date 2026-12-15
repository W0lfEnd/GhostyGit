$ErrorActionPreference = 'Stop'
$taskRoot = Split-Path -Parent $PSScriptRoot
$taskFixture = Join-Path $taskRoot ('.references\changes-smoke-' + [guid]::NewGuid().ToString('N'))
$taskArtifacts = Join-Path $taskRoot 'artifacts\changes-smoke'
[System.IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
$taskResultPath = Join-Path $taskArtifacts 'result.json'
[ordered]@{ result = 'running'; fixture = $taskFixture } | ConvertTo-Json | Set-Content -LiteralPath $taskResultPath
& python (Join-Path $PSScriptRoot 'create-fixture.py') $taskFixture
if ($LASTEXITCODE -ne 0) { throw 'Cannot create the isolated changes fixture.' }
. (Join-Path $PSScriptRoot 'native-input.ps1')

Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class ChangesSmokeInput {
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern IntPtr SendMessageW(IntPtr w,uint m,IntPtr p,IntPtr l);
 [DllImport("kernel32.dll")] public static extern uint GetCurrentThreadId();
 [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr w,out uint pid);
 [DllImport("user32.dll")] public static extern bool AttachThreadInput(uint a,uint b,bool attach);
 [DllImport("user32.dll")] public static extern bool GetKeyboardState(byte[] state);
 [DllImport("user32.dll")] public static extern bool SetKeyboardState(byte[] state);
 [DllImport("user32.dll")] public static extern uint MapVirtualKey(uint key,uint type);
 static void Modifiers(IntPtr w,bool shift,bool control,Action action) {
   uint pid;uint target=GetWindowThreadProcessId(w,out pid),caller=GetCurrentThreadId();
   if(!AttachThreadInput(caller,target,true)) throw new Exception("Cannot attach the isolated input queues.");
   byte[] previous=new byte[256];
   try {
     if(!GetKeyboardState(previous)) throw new Exception("Cannot read the keyboard state.");
     byte[] state=new byte[256]; if(shift) state[16]=state[160]=128;if(control) state[17]=state[162]=128;
     if(!SetKeyboardState(state)) throw new Exception("Cannot set the test keyboard state.");
     action();
   } finally { SetKeyboardState(previous);AttachThreadInput(caller,target,false); }
 }
 public static void Click(IntPtr w,int x,int y,bool shift=false,bool control=false) {
   Modifiers(w,shift,control,()=>{var p=new IntPtr(x+(y<<16));int flags=(shift?4:0)|(control?8:0);SendMessageW(w,0x200,new IntPtr(flags),p);SendMessageW(w,0x201,new IntPtr(flags|1),p);SendMessageW(w,0x202,new IntPtr(flags),p);});
 }
 public static void Key(IntPtr w,int key,bool shift=false,bool control=false) {
   Modifiers(w,shift,control,()=>{int scan=(int)MapVirtualKey((uint)key,0),flags=1+(scan<<16);if(key>=33&&key<=40)flags|=0x01000000;
     SendMessageW(w,0x100,new IntPtr(key),new IntPtr(flags));SendMessageW(w,0x101,new IntPtr(key),new IntPtr(unchecked(flags|(int)0xC0000000)));});
 }
 public static void Type(IntPtr w,string text) { foreach(char c in text) SendMessageW(w,0x102,new IntPtr(c),IntPtr.Zero); }
}
'@

$taskLog = Join-Path $taskArtifacts 'events.log'
$taskInfo = New-Object System.Diagnostics.ProcessStartInfo
$taskInfo.FileName = if ($env:RUSTGIT_NATIVE_TEST_EXECUTABLE) { $env:RUSTGIT_NATIVE_TEST_EXECUTABLE } else { Join-Path $taskRoot 'target\release\ghostygit.exe' }
$taskInfo.ArgumentList.Add($taskFixture)
$taskInfo.Environment['RUSTGIT_WATCH_DIAGNOSTICS'] = '1'
$taskInfo.Environment['RUSTGIT_DATA_DIR'] = $taskFixture + '-app-data'
$taskInfo.UseShellExecute = $false
$taskInfo.RedirectStandardError = $true
$taskProcess = [System.Diagnostics.Process]::Start($taskInfo)
$taskLogStream = [System.IO.FileStream]::new($taskLog,[System.IO.FileMode]::Create,[System.IO.FileAccess]::Write,[System.IO.FileShare]::ReadWrite,1,$true)
$taskCopy = $taskProcess.StandardError.BaseStream.CopyToAsync($taskLogStream)

function Read-ChangesLog {
    $reader = [System.IO.StreamReader]::new([System.IO.File]::Open($taskLog,[System.IO.FileMode]::Open,[System.IO.FileAccess]::Read,[System.IO.FileShare]::ReadWrite))
    try { return $reader.ReadToEnd() } finally { $reader.Dispose() }
}
function Wait-ChangesLog([scriptblock] $Condition) {
    for ($attempt = 0; $attempt -lt 100; $attempt++) {
        $taskProcess.Refresh()
        if ($taskProcess.HasExited) { throw 'The client exited during the changes test.' }
        $content = Read-ChangesLog
        if (& $Condition $content) { return $content }
        Start-Sleep -Milliseconds 100
    }
    throw ('The changes view did not reach its expected state. Log: ' + $content)
}
function Last-Selection([string] $Log) {
    $records = [regex]::Matches($Log,'UI_CHANGE[^\r\n]*')
    if ($records.Count -eq 0) { return '' }
    return $records[$records.Count - 1].Value
}
function Wait-Selection([string] $Cursor,[int] $Selected,[int] $Checked) {
    $null = Wait-ChangesLog { param($log)
        $record = Last-Selection $log
        $record.Contains($Cursor) -and $record.Contains("selected=$Selected checked=$Checked ")
    }
}

try {
    $null = Wait-ChangesLog { param($log) $log.Contains('STATE kind=Snapshot') }
    $taskHandle = [PushSmokeInput]::FindMain($taskProcess.Id)
    if($taskHandle -eq [IntPtr]::Zero){throw 'Cannot locate the Changes test window.'}
    [ChangesSmokeInput]::Click($taskHandle,170,160)
    Wait-Selection 'File("src/main.rs")' 1 2
    $null = Wait-ChangesLog { param($log) $log.Contains('PREVIEW patch=') }
    $taskStatusCount = [regex]::Matches((Read-ChangesLog),'STATE kind=Status').Count
    [System.IO.File]::AppendAllText((Join-Path $taskFixture 'README.md'), "`nExternal status marker.`n")
    $null = Wait-ChangesLog { param($log) [regex]::Matches($log,'STATE kind=Status').Count -gt $taskStatusCount }
    Wait-Selection 'File("src/main.rs")' 1 2
    & (Join-Path $PSScriptRoot 'capture-window.ps1') -ProcessId $taskProcess.Id -OutputPath (Join-Path $taskArtifacts '01-selected.png')

    [ChangesSmokeInput]::Key($taskHandle,32)
    Wait-Selection 'File("src/main.rs")' 1 1
    & (Join-Path $PSScriptRoot 'capture-window.ps1') -ProcessId $taskProcess.Id -OutputPath (Join-Path $taskArtifacts '02-partial-inclusion.png')
    [ChangesSmokeInput]::Key($taskHandle,40,$true)
    Wait-Selection 'File("README.md")' 2 1
    [ChangesSmokeInput]::Key($taskHandle,32)
    Wait-Selection 'File("README.md")' 2 2
    [ChangesSmokeInput]::Click($taskHandle,170,160,$false,$true)
    Wait-Selection 'File("src/main.rs")' 1 2
    [ChangesSmokeInput]::Key($taskHandle,32)
    Wait-Selection 'File("src/main.rs")' 1 1
    [ChangesSmokeInput]::Click($taskHandle,84,134)
    Wait-Selection 'Group(false)' 1 2

    [ChangesSmokeInput]::Key($taskHandle,37)
    [ChangesSmokeInput]::Key($taskHandle,39)
    [ChangesSmokeInput]::Key($taskHandle,39)
    Wait-Selection 'File("src/main.rs")' 1 2
    [ChangesSmokeInput]::Key($taskHandle,35)
    Wait-Selection 'Group(true)' 1 2
    [ChangesSmokeInput]::Key($taskHandle,39)
    [ChangesSmokeInput]::Key($taskHandle,40)
    Wait-Selection 'File("src/new_file.rs")' 1 2
    [ChangesSmokeInput]::Key($taskHandle,32)
    Wait-Selection 'File("src/new_file.rs")' 1 3
    [ChangesSmokeInput]::Key($taskHandle,13)
    $null = Wait-ChangesLog { param($log) $log.Contains('PREVIEW patch=') -and $log.Contains('pub struct Untracked') }
    & (Join-Path $PSScriptRoot 'capture-window.ps1') -ProcessId $taskProcess.Id -OutputPath (Join-Path $taskArtifacts '03-keyboard-diff.png')
    $taskClosedCount = [regex]::Matches((Read-ChangesLog),'EDITOR closed id=').Count
    [ChangesSmokeInput]::Key($taskHandle,27)
    $null = Wait-ChangesLog { param($log) [regex]::Matches($log,'EDITOR closed id=').Count -gt $taskClosedCount }
    [ChangesSmokeInput]::Click($taskHandle,170,186)
    Wait-Selection 'File("README.md")' 1 3
    Start-Sleep -Milliseconds 600
    [ChangesSmokeInput]::Click($taskHandle,170,186)
    Start-Sleep -Milliseconds 60
    [ChangesSmokeInput]::Click($taskHandle,170,186)
    $null = Wait-ChangesLog { param($log) $log.Contains('Review, commit, and push your changes.') }
    & (Join-Path $PSScriptRoot 'capture-window.ps1') -ProcessId $taskProcess.Id -OutputPath (Join-Path $taskArtifacts '04-double-click-diff.png')

    [ChangesSmokeInput]::Click($taskHandle,100,620)
    Start-Sleep -Milliseconds 150
    [ChangesSmokeInput]::Type($taskHandle,'Commit from changes keyboard test')
    Start-Sleep -Milliseconds 250
    & (Join-Path $PSScriptRoot 'capture-window.ps1') -ProcessId $taskProcess.Id -OutputPath (Join-Path $taskArtifacts '05-message.png')
    [ChangesSmokeInput]::Click($taskHandle,90,864)
    for ($attempt = 0; $attempt -lt 80; $attempt++) {
        $subject = & git -C $taskFixture log -1 --format=%s
        if ($subject -eq 'Commit from changes keyboard test') { break }
        Start-Sleep -Milliseconds 100
    }
    if ($subject -ne 'Commit from changes keyboard test') { throw 'The selected files did not commit.' }
    $status = @(& git -C $taskFixture status --porcelain)
    if ($status.Count -ne 1 -or $status[0] -ne '?? notes.txt') { throw ('The commit included the wrong files: ' + ($status -join ', ')) }
    $taskProcess.Refresh()
    [ordered]@{
        result = 'passed'
        fixture = $taskFixture
        single_click_opens_diff = $true
        keyboard_navigation = $true
        shift_range_selection = $true
        ctrl_toggle_selection = $true
        space_toggles_inclusion = $true
        enter_and_double_click_open_diff = $true
        commit = (& git -C $taskFixture rev-parse HEAD)
        unselected_file_preserved = 'notes.txt'
        working_set_mib = [math]::Round($taskProcess.WorkingSet64 / 1MB,2)
        private_memory_mib = [math]::Round($taskProcess.PrivateMemorySize64 / 1MB,2)
    } | ConvertTo-Json | Tee-Object -FilePath $taskResultPath
} catch {
    if (-not $taskProcess.HasExited) { & (Join-Path $PSScriptRoot 'capture-window.ps1') -ProcessId $taskProcess.Id -OutputPath (Join-Path $taskArtifacts 'failure.png') }
    [ordered]@{ result = 'failed'; fixture = $taskFixture; error = $_.Exception.Message } | ConvertTo-Json | Set-Content -LiteralPath $taskResultPath
    throw
} finally {
    $taskProcess.Refresh()
    if (-not $taskProcess.HasExited) {
        $taskHandle = [PushSmokeInput]::FindMain($taskProcess.Id)
        [void][PushSmokeInput]::SendMessageW($taskHandle,0x10,[IntPtr]::Zero,[IntPtr]::Zero)
        if (-not $taskProcess.WaitForExit(5000)) { $taskProcess.Kill(); $taskProcess.WaitForExit() }
    }
    if ($taskProcess.WaitForExit(5000)) { $null = $taskCopy.GetAwaiter().GetResult(); $taskLogStream.Dispose() }
}
