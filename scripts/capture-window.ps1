param(
    [Parameter(Mandatory = $true)] [int] $ProcessId,
    [Parameter(Mandatory = $true)] [string] $OutputPath,
    [long] $WindowHandle = 0
)

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class GitClientCapture {
    [StructLayout(LayoutKind.Sequential)]
    public struct Rect { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr hWnd, out Rect rect);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr hWnd, IntPtr hdc, uint flags);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint processId);
    [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
}
'@

$taskProcess = Get-Process -Id $ProcessId
$taskHandle = if ($WindowHandle) { [IntPtr]$WindowHandle } else { $taskProcess.MainWindowHandle }
if ($taskHandle -eq [IntPtr]::Zero) { throw 'The process has no main window.' }
$taskOwner = 0u
[void][GitClientCapture]::GetWindowThreadProcessId($taskHandle,[ref]$taskOwner)
if ($taskOwner -ne $ProcessId) { throw 'The window belongs to a different process.' }
$taskPreviousDpi = [GitClientCapture]::SetThreadDpiAwarenessContext([IntPtr](-4))
$taskRect = New-Object GitClientCapture+Rect
[void][GitClientCapture]::GetClientRect($taskHandle, [ref]$taskRect)
$taskBitmap = New-Object System.Drawing.Bitmap($taskRect.Right, $taskRect.Bottom)
$taskGraphics = [System.Drawing.Graphics]::FromImage($taskBitmap)
$taskHdc = $taskGraphics.GetHdc()
try {
    if (-not [GitClientCapture]::PrintWindow($taskHandle, $taskHdc, 3)) { throw 'Cannot capture the client window.' }
} finally {
    $taskGraphics.ReleaseHdc($taskHdc)
    $taskGraphics.Dispose()
    [void][GitClientCapture]::SetThreadDpiAwarenessContext($taskPreviousDpi)
}
try {
    $taskAbsoluteOutput = [System.IO.Path]::GetFullPath($OutputPath)
    [System.IO.Directory]::CreateDirectory([System.IO.Path]::GetDirectoryName($taskAbsoluteOutput)) | Out-Null
    $taskBitmap.Save($taskAbsoluteOutput, [System.Drawing.Imaging.ImageFormat]::Png)
    Write-Output $taskAbsoluteOutput
} finally {
    $taskBitmap.Dispose()
}
