param([switch] $Baseline)
$ErrorActionPreference = 'Stop'
$taskRoot = Split-Path -Parent $PSScriptRoot
$taskArtifacts = Join-Path $taskRoot 'artifacts\closed-diagnostics-smoke'
$taskFixture = Join-Path $taskRoot ('.references\closed-diagnostics-' + [guid]::NewGuid().ToString('N'))
[System.IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
$taskRepo = & python (Join-Path $PSScriptRoot 'create-rejection-fixture.py') $taskFixture
if ($LASTEXITCODE -ne 0) { throw 'Cannot create the isolated diagnostic fixture.' }
. (Join-Path $PSScriptRoot 'native-input.ps1')
if (-not ('ClosedDiagnosticInput' -as [type])) {
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class ClosedDiagnosticInput {
 [StructLayout(LayoutKind.Sequential)] public struct Point { public int X,Y; }
 [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr hwnd,ref Point point);
 [DllImport("user32.dll")] public static extern bool IsZoomed(IntPtr hwnd);
 [DllImport("user32.dll")] public static extern IntPtr SendMessageW(IntPtr hwnd,uint message,IntPtr wparam,IntPtr lparam);
 public static void CaptionDoubleClick(IntPtr hwnd) {
   var p=new Point{X=800,Y=20};ClientToScreen(hwnd,ref p);
   SendMessageW(hwnd,0xA3,new IntPtr(2),new IntPtr((p.Y<<16)|(p.X&0xffff)));
 }
}
'@
}
$taskInfo = [System.Diagnostics.ProcessStartInfo]::new()
$taskInfo.FileName = Join-Path $taskRoot 'target\release\ghostygit.exe'
$taskInfo.ArgumentList.Add($taskRepo)
$taskInfo.UseShellExecute = $false
$taskInfo.RedirectStandardError = $true
$taskInfo.Environment['RUSTGIT_WATCH_DIAGNOSTICS'] = '1'
$taskInfo.Environment['RUSTGIT_DATA_DIR'] = Join-Path $taskFixture 'data'
$null = $taskInfo.Environment.Remove('RUSTGIT_DIAGNOSTICS_LOG')
$taskApp = [System.Diagnostics.Process]::Start($taskInfo)
try {
    $taskWindow = [IntPtr]::Zero
    for ($taskAttempt=0; $taskAttempt -lt 100; $taskAttempt++) {
        if ($taskApp.HasExited) { throw 'The diagnostic fixture exited before the test.' }
        $taskWindow = [PushSmokeInput]::FindMain($taskApp.Id)
        if ($taskWindow -ne [IntPtr]::Zero) { break }
        Start-Sleep -Milliseconds 100
    }
    if ($taskWindow -eq [IntPtr]::Zero) { throw 'The diagnostic fixture did not open.' }
    Start-Sleep -Milliseconds 700
    $taskApp.StandardError.Close()
    [ClosedDiagnosticInput]::CaptionDoubleClick($taskWindow)
    Start-Sleep -Milliseconds 400
    if ($Baseline) {
        if (-not $taskApp.WaitForExit(3000)) { throw 'The previous diagnostic crash did not occur.' }
        [ordered]@{result='reproduced'; process_id=$taskApp.Id; exit_code=$taskApp.ExitCode} | ConvertTo-Json | Set-Content (Join-Path $taskArtifacts 'baseline.json')
        Get-Content (Join-Path $taskArtifacts 'baseline.json')
    } else {
        if ($taskApp.HasExited) { throw 'The client crashed after its stderr pipe closed.' }
        if (-not [ClosedDiagnosticInput]::IsZoomed($taskWindow)) { throw 'The caption stopped responding after stderr closed.' }
        [ClosedDiagnosticInput]::CaptionDoubleClick($taskWindow)
        if ([ClosedDiagnosticInput]::IsZoomed($taskWindow)) { throw 'The caption did not restore the window after stderr closed.' }
        [PushSmokeInput]::Key($taskWindow,116)
        Start-Sleep -Milliseconds 500
        if ($taskApp.HasExited) { throw 'The worker diagnostics crashed after stderr closed.' }
        [ordered]@{result='passed'; fixture=$taskFixture; stderr_closed=$true; caption_responds=$true; refresh_responds=$true} | ConvertTo-Json | Set-Content (Join-Path $taskArtifacts 'result.json')
        Get-Content (Join-Path $taskArtifacts 'result.json')
    }
} finally {
    if (-not $taskApp.HasExited) {
        [void]$taskApp.CloseMainWindow()
        if (-not $taskApp.WaitForExit(3000)) { $taskApp.Kill(); $taskApp.WaitForExit() }
    }
}
