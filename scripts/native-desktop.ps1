param([Parameter(Mandatory=$true)][string]$TestScript,[Parameter(Mandatory=$true)][string]$OutputPath)
$ErrorActionPreference='Stop'
$taskRoot=[IO.Path]::GetFullPath((Split-Path -Parent $PSScriptRoot))
$taskScript=[IO.Path]::GetFullPath($(if([IO.Path]::IsPathRooted($TestScript)){$TestScript}else{Join-Path $taskRoot $TestScript}))
$taskOutput=[IO.Path]::GetFullPath($(if([IO.Path]::IsPathRooted($OutputPath)){$OutputPath}else{Join-Path $taskRoot $OutputPath}))
if(-not $taskScript.StartsWith($taskRoot+[IO.Path]::DirectorySeparatorChar,[StringComparison]::OrdinalIgnoreCase) -or -not $taskOutput.StartsWith($taskRoot+[IO.Path]::DirectorySeparatorChar,[StringComparison]::OrdinalIgnoreCase)){throw 'The isolated test must stay inside this workspace.'}
if(-not (Test-Path -LiteralPath $taskScript -PathType Leaf)){throw 'The test script is unavailable.'}
Add-Type @'
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;
using System.Text;
public static class NativeTestDesktop {
 [StructLayout(LayoutKind.Sequential,CharSet=CharSet.Unicode)] struct Startup {
   public uint Size;public string Reserved,Desktop,Title;public uint X,Y,Width,Height,CharsX,CharsY,Fill,Flags;
   public ushort Show,ReservedCount;public IntPtr ReservedBytes,StdIn,StdOut,StdError;
 }
 [StructLayout(LayoutKind.Sequential)] struct ProcessInfo {public IntPtr Process,Thread;public uint ProcessId,ThreadId;}
 [DllImport("user32.dll",CharSet=CharSet.Unicode,SetLastError=true)] static extern IntPtr CreateDesktopW(string name,IntPtr device,IntPtr mode,uint flags,uint access,IntPtr security);
 [DllImport("user32.dll",SetLastError=true)] static extern bool CloseDesktop(IntPtr desktop);
 [DllImport("kernel32.dll",CharSet=CharSet.Unicode,SetLastError=true)] static extern bool CreateProcessW(string app,StringBuilder command,IntPtr processSecurity,IntPtr threadSecurity,bool inherit,uint flags,IntPtr environment,string directory,ref Startup startup,out ProcessInfo process);
 [DllImport("kernel32.dll",SetLastError=true)] static extern uint WaitForSingleObject(IntPtr handle,uint milliseconds);
 [DllImport("kernel32.dll",SetLastError=true)] static extern bool GetExitCodeProcess(IntPtr process,out uint code);
 [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr handle);
 static string Quote(string value) {
   var result=new StringBuilder("\"");int slashes=0;
   foreach(char c in value){if(c=='\\'){slashes++;continue;}if(c=='\"'){result.Append('\\',slashes*2+1);result.Append(c);slashes=0;continue;}result.Append('\\',slashes);slashes=0;result.Append(c);}
   result.Append('\\',slashes*2);result.Append('"');return result.ToString();
 }
 public static int Run(string powershell,string driver,string script,string output,string directory) {
   string name="RustGitTest-"+Guid.NewGuid().ToString("N");
   IntPtr desktop=CreateDesktopW(name,IntPtr.Zero,IntPtr.Zero,0,0x10000000,IntPtr.Zero);
   if(desktop==IntPtr.Zero)throw new Win32Exception(Marshal.GetLastWin32Error());
   ProcessInfo process=new ProcessInfo();
   try {
     var startup=new Startup{Size=(uint)Marshal.SizeOf<Startup>(),Desktop="WinSta0\\"+name};
     var command=new StringBuilder(Quote(powershell)+" -NoLogo -NoProfile -NonInteractive -File "+Quote(driver)+" -TestScript "+Quote(script)+" -OutputPath "+Quote(output));
     if(!CreateProcessW(powershell,command,IntPtr.Zero,IntPtr.Zero,false,0x08000000,IntPtr.Zero,directory,ref startup,out process))throw new Win32Exception(Marshal.GetLastWin32Error());
     System.Console.WriteLine("NATIVE_DESKTOP process={0} name={1}",process.ProcessId,name);
     uint wait=WaitForSingleObject(process.Process,0xffffffff);
     if(wait!=0)throw new Win32Exception(Marshal.GetLastWin32Error());
     uint code;if(!GetExitCodeProcess(process.Process,out code))throw new Win32Exception(Marshal.GetLastWin32Error());
     return unchecked((int)code);
   } finally {if(process.Thread!=IntPtr.Zero)CloseHandle(process.Thread);if(process.Process!=IntPtr.Zero)CloseHandle(process.Process);CloseDesktop(desktop);}
 }
}
'@
$taskDriver=Join-Path $PSScriptRoot 'native-desktop-driver.ps1'
$taskPowerShell=(Get-Process -Id $PID).Path
$taskExit=[NativeTestDesktop]::Run($taskPowerShell,$taskDriver,$taskScript,$taskOutput,$taskRoot)
"NATIVE_DESKTOP exit=$taskExit log=$taskOutput"
exit $taskExit
