param([switch] $Baseline)
$ErrorActionPreference = 'Stop'
$taskRoot = Split-Path -Parent $PSScriptRoot
$taskFixture = Join-Path $taskRoot ('.references\window-drag-smoke-' + [guid]::NewGuid().ToString('N'))
$taskArtifacts = Join-Path $taskRoot 'artifacts\window-drag-smoke'
[System.IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
$taskRepo = & python (Join-Path $PSScriptRoot 'create-rejection-fixture.py') $taskFixture
if ($LASTEXITCODE -ne 0) { throw 'Cannot create the isolated window fixture.' }
$taskData = Join-Path $taskFixture 'data'
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')
if (-not ('WindowDragInput' -as [type])) {
Add-Type @'
using System;
using System.Runtime.InteropServices;
using System.Threading;
public static class WindowDragInput {
 [StructLayout(LayoutKind.Sequential)] public struct Point { public int X,Y; }
 [StructLayout(LayoutKind.Sequential)] public struct Rect { public int Left,Top,Right,Bottom; }
 [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr hwnd, ref Point p);
 [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hwnd, out Rect rect);
 [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr hwnd,uint m,IntPtr w,IntPtr l);
 [DllImport("user32.dll")] public static extern IntPtr SendMessageW(IntPtr hwnd,uint m,IntPtr w,IntPtr l);
 [DllImport("user32.dll")] public static extern bool IsZoomed(IntPtr hwnd);
 public static IntPtr Packed(int x,int y) { return new IntPtr((y<<16)|(x&0xffff)); }
 public static long Hit(IntPtr hwnd,int x,int y) {
   SendMessageW(hwnd,0x200,IntPtr.Zero,Packed(x,y)); Thread.Sleep(200);
   var p=new Point{X=x,Y=y}; ClientToScreen(hwnd,ref p);
   return SendMessageW(hwnd,0x84,IntPtr.Zero,Packed(p.X,p.Y)).ToInt64();
 }
 public static void DoubleClickCaption(IntPtr hwnd,int x,int y) {
   var p=new Point{X=x,Y=y};ClientToScreen(hwnd,ref p);
   SendMessageW(hwnd,0xA3,new IntPtr(2),Packed(p.X,p.Y));Thread.Sleep(200);
 }
 public static void PressCaption(IntPtr hwnd,int x,int y) {
   var p=new Point{X=x,Y=y};ClientToScreen(hwnd,ref p);
   PostMessageW(hwnd,0xA1,new IntPtr(2),Packed(p.X,p.Y));Thread.Sleep(150);
   PostMessageW(hwnd,0x1F,IntPtr.Zero,IntPtr.Zero);Thread.Sleep(100);
 }
 public static int[] MoveInSystemLoop(IntPtr hwnd) {
   Rect before;if(!GetWindowRect(hwnd,out before))throw new Exception("Cannot read the window position before movement.");
   // Keyboard move mode avoids any dependence on the physical mouse button state.
   PostMessageW(hwnd,0x112,new IntPtr(0xF010),IntPtr.Zero);Thread.Sleep(250);
   foreach(int key in new[]{39,39,39,40,40,40}) {
     PostMessageW(hwnd,0x100,new IntPtr(key),new IntPtr(1));Thread.Sleep(60);
     PostMessageW(hwnd,0x101,new IntPtr(key),new IntPtr(unchecked((int)0xC0000001)));
   }
   PostMessageW(hwnd,0x100,new IntPtr(13),new IntPtr(1));Thread.Sleep(200);
   PostMessageW(hwnd,0x101,new IntPtr(13),new IntPtr(unchecked((int)0xC0000001)));
   PostMessageW(hwnd,0x1F,IntPtr.Zero,IntPtr.Zero);Thread.Sleep(100);
   Rect after;if(!GetWindowRect(hwnd,out after))throw new Exception("The window closed during movement.");
   return new[]{before.Left,before.Top,after.Left,after.Top};
 }
}
'@
}
try {
    Start-Rejected 'window-drag'
    $taskMainHit=[WindowDragInput]::Hit($taskMain,800,20)
    if ($Baseline) {
        [ordered]@{ result= $(if ($taskMainHit -eq 1) {'reproduced'} else {'different-state'}); main_titlebar_hit=$taskMainHit; fixture=$taskFixture } | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $taskArtifacts 'baseline.json')
        Get-Content (Join-Path $taskArtifacts 'baseline.json')
    } else {
        if ($taskMainHit -ne 2) { throw "The main title bar is not HTCAPTION: $taskMainHit" }
        $taskRepoHit=[WindowDragInput]::Hit($taskMain,150,20)
        if ($taskRepoHit -ne 1) { throw "The repository control is a drag area: $taskRepoHit" }
        [WindowDragInput]::PressCaption($taskMain,800,20)
        if ((Read-RejectedLog) -notmatch 'WINDOW input .*message=274 wparam=61458') { throw 'The caption press did not reach the Windows move command.' }
        $taskLoopMove=[WindowDragInput]::MoveInSystemLoop($taskMain)
        $taskLoopChanged=$taskLoopMove[0] -ne $taskLoopMove[2] -or $taskLoopMove[1] -ne $taskLoopMove[3]
        if (-not $taskLoopChanged) { throw ('The native caption move loop did not move the window: ' + ($taskLoopMove -join ',') + '. Log: ' + (Read-RejectedLog)) }
        Capture-Rejected '01-main-after-move.png' $taskMain
        [WindowDragInput]::DoubleClickCaption($taskMain,800,20)
        if (-not [WindowDragInput]::IsZoomed($taskMain)) { throw 'The caption double click did not maximize the main window.' }
        [WindowDragInput]::DoubleClickCaption($taskMain,800,20)
        if ([WindowDragInput]::IsZoomed($taskMain)) { throw 'The caption double click did not restore the main window.' }
        [PushSmokeInput]::Click($taskMain,150,20)
        $taskOverlayHit=[WindowDragInput]::Hit($taskMain,800,20)
        if ($taskOverlayHit -ne 1) { throw 'The repository popup did not block the title bar drag area.' }
        [PushSmokeInput]::Key($taskMain,27)
        [PushSmokeInput]::Click($taskMain,600,134)
        [PushSmokeInput]::Key($taskMain,75,$true,$true)
        Wait-Rejected { (Find-Rejected 'Push Commits to rejection-fixture') -ne [IntPtr]::Zero }
        $taskPush=Find-Rejected 'Push Commits to rejection-fixture'
        Capture-Rejected '02-push-titlebar.png' $taskPush
        $taskPushHit=[WindowDragInput]::Hit($taskPush,300,20)
        $taskPushClose=[WindowDragInput]::Hit($taskPush,784,20)
        if ($taskPushHit -ne 2 -or $taskPushClose -ne 1) { throw "Invalid Push drag areas: title=$taskPushHit close=$taskPushClose" }
        [WindowDragInput]::PressCaption($taskPush,300,20)
        $taskPushMove=[WindowDragInput]::MoveInSystemLoop($taskPush)
        if ($taskPushMove[0] -eq $taskPushMove[2] -and $taskPushMove[1] -eq $taskPushMove[3]) { throw 'The native caption move loop did not move the Push window.' }
        $taskNativeLog=Read-RejectedLog
        if ([regex]::Matches($taskNativeLog,'WINDOW move_loop .*message=561').Count -lt 2 -or [regex]::Matches($taskNativeLog,'WINDOW move_loop .*message=562').Count -lt 2) { throw 'The windows did not enter and exit their native move loops.' }
        [ordered]@{
            result='passed'
            fixture=$taskFixture
            main_titlebar_hit=$taskMainHit
            repository_control_hit=$taskRepoHit
            push_titlebar_hit=$taskPushHit
            push_close_hit=$taskPushClose
            caption_forwards_move_command=$true
            native_system_loop_move=$taskLoopMove
            native_system_loop_changed_position=$taskLoopChanged
            push_native_system_loop_move=$taskPushMove
            maximize_restore_verified=$true
            popup_blocks_caption_drag=($taskOverlayHit -eq 1)
            physical_mouse_drag_verified=$false
        } | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $taskArtifacts 'result.json')
        Get-Content (Join-Path $taskArtifacts 'result.json')
    }
} finally { Stop-Rejected }

