param(
    [Parameter(Mandatory = $true)] [int] $ProcessId,
    [int] $Key,
    [switch] $ListOnly,
    [switch] $Control,
    [switch] $Shift
)

$ErrorActionPreference = 'Stop'
if (-not ('ReferenceKeyboard' -as [type])) {
Add-Type @'
using System;
using System.Text;
using System.Runtime.InteropServices;
public static class ReferenceKeyboard {
 [StructLayout(LayoutKind.Sequential)] public struct GuiInfo {public int Size;public uint Flags;public IntPtr Active,Focus,Capture,MenuOwner,MoveSize,Caret;public int Left,Top,Right,Bottom;}
 public delegate bool Callback(IntPtr w,IntPtr d);
 [DllImport("user32.dll")] public static extern bool EnumWindows(Callback callback,IntPtr data);
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern int GetWindowText(IntPtr w,StringBuilder text,int size);
 [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr w,out uint pid);
 [DllImport("user32.dll")] public static extern bool GetGUIThreadInfo(uint thread,ref GuiInfo info);
 [DllImport("kernel32.dll")] public static extern uint GetCurrentThreadId();
 [DllImport("user32.dll")] public static extern bool AttachThreadInput(uint a,uint b,bool attach);
 [DllImport("user32.dll")] public static extern bool GetKeyboardState(byte[] state);
 [DllImport("user32.dll")] public static extern bool SetKeyboardState(byte[] state);
 [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr w,uint m,IntPtr p,IntPtr l);
 [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr w);
 [DllImport("user32.dll")] public static extern uint MapVirtualKey(uint key,uint type);
 public static void Key(IntPtr window,int key,bool control,bool shift) {
  uint pid;uint target=GetWindowThreadProcessId(window,out pid),caller=GetCurrentThreadId();
  if(!AttachThreadInput(caller,target,true))throw new Exception("Cannot attach reference input.");byte[] previous=new byte[256];
  try {GetKeyboardState(previous);byte[] state=new byte[256];if(control)state[17]=state[162]=128;if(shift)state[16]=state[160]=128;SetKeyboardState(state);
   var info=new GuiInfo {Size=Marshal.SizeOf<GuiInfo>()};GetGUIThreadInfo(target,ref info);IntPtr receiver=info.Focus==IntPtr.Zero?window:info.Focus;
   if(control)PostMessageW(receiver,0x100,new IntPtr(17),new IntPtr(0x001D0001));if(shift)PostMessageW(receiver,0x100,new IntPtr(16),new IntPtr(0x002A0001));
   int flags=1+((int)MapVirtualKey((uint)key,0)<<16);PostMessageW(receiver,0x100,new IntPtr(key),new IntPtr(flags));System.Threading.Thread.Sleep(150);PostMessageW(receiver,0x101,new IntPtr(key),new IntPtr(unchecked(flags|(int)0xC0000000)));
   if(shift)PostMessageW(receiver,0x101,new IntPtr(16),new IntPtr(unchecked((int)0xC02A0001)));if(control)PostMessageW(receiver,0x101,new IntPtr(17),new IntPtr(unchecked((int)0xC01D0001)));System.Threading.Thread.Sleep(150);
  }finally{SetKeyboardState(previous);AttachThreadInput(caller,target,false);}
 }
 public static string Windows(uint process) {var result=new StringBuilder();EnumWindows((w,d)=>{uint pid;GetWindowThreadProcessId(w,out pid);if(pid==process&&IsWindowVisible(w)){var title=new StringBuilder(512);GetWindowText(w,title,512);result.AppendLine(w+" | "+title);}return true;},IntPtr.Zero);return result.ToString();}
}
'@
}
$taskRoot = Split-Path -Parent $PSScriptRoot
$taskProcess = Get-Process -Id $ProcessId
if ($taskProcess.Path -ne (Join-Path $taskRoot '.references/runtime/rebased-1.1.24/bin/rebased64.exe')) {
    throw 'The process is not the isolated Rebased reference.'
}
if (-not $ListOnly) { [ReferenceKeyboard]::Key($taskProcess.MainWindowHandle,$Key,$Control.IsPresent,$Shift.IsPresent) }
[ReferenceKeyboard]::Windows([uint32]$ProcessId)
