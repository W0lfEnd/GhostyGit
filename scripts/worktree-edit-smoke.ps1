$ErrorActionPreference='Stop'
$taskRoot=Split-Path -Parent $PSScriptRoot
$taskRepo=Join-Path $taskRoot ('.references/worktree-edit-'+[guid]::NewGuid().ToString('N'))
$taskData=$taskRepo+'-app-data'
$taskArtifacts=Join-Path $taskRoot 'artifacts/worktree-edit-smoke'
[IO.Directory]::CreateDirectory($taskRepo)|Out-Null
[IO.Directory]::CreateDirectory($taskArtifacts)|Out-Null
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')

Add-Type @'
using System;
using System.Text;
using System.Runtime.InteropServices;
public static class WorktreeEditControls {
    [StructLayout(LayoutKind.Sequential)] public struct Rect { public int Left, Top, Right, Bottom; }
    delegate bool ChildCallback(IntPtr child, IntPtr state);
    [DllImport("user32.dll")] static extern bool EnumChildWindows(IntPtr window, ChildCallback callback, IntPtr state);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetWindowText(IntPtr window, StringBuilder text, int size);
    [DllImport("user32.dll")] static extern bool GetClientRect(IntPtr window, out Rect rect);
    [DllImport("user32.dll")] public static extern bool IsZoomed(IntPtr window);
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr window);
    [DllImport("user32.dll")] static extern IntPtr SendMessageW(IntPtr window, uint msg, IntPtr w, IntPtr l);
    public static int[] Size(IntPtr window) {
        if (!GetClientRect(window, out Rect rect)) throw new InvalidOperationException("Client rectangle unavailable.");
        return new[] { rect.Right, rect.Bottom };
    }
    public static bool ClickButton(IntPtr window, string title) {
        IntPtr found = IntPtr.Zero;
        EnumChildWindows(window, (child, unused) => {
            StringBuilder text = new StringBuilder(128);
            GetWindowText(child, text, 128);
            if (text.ToString() != title) return true;
            found = child;
            return false;
        }, IntPtr.Zero);
        if (found == IntPtr.Zero) return false;
        SendMessageW(found, 0xf5, IntPtr.Zero, IntPtr.Zero);
        return true;
    }
}
'@

$active=Join-Path $taskRepo 'a-active.txt'
$added=Join-Path $taskRepo 'b-added.txt'
$deleteA=Join-Path $taskRepo 'c-delete.txt'
$deleteB=Join-Path $taskRepo 'd-delete.txt'
$null=Test-RejectedGit $taskRepo @('init','--initial-branch=main')
$null=Test-RejectedGit $taskRepo @('config','user.name','Fixture')
$null=Test-RejectedGit $taskRepo @('config','user.email','fixture@example.invalid')
$null=Test-RejectedGit $taskRepo @('config','commit.gpgsign','false')
$null=Test-RejectedGit $taskRepo @('config','core.autocrlf','false')
foreach($path in @($active,$deleteA,$deleteB)){[IO.File]::WriteAllText($path,"base`n")}
$null=Test-RejectedGit $taskRepo @('add','.')
$null=Test-RejectedGit $taskRepo @('commit','-m','Baseline')
foreach($path in @($active,$added,$deleteA,$deleteB)){[IO.File]::WriteAllText($path,"edit`n")}
$null=Test-RejectedGit $taskRepo @('add','b-added.txt')
$index=Test-RejectedGit $taskRepo @('write-tree')

function Replace-FirstLine([int]$X,[string]$Value) {
    [PushSmokeInput]::Click($taskMain,$X,160)
    [PushSmokeInput]::Key($taskMain,36)
    [PushSmokeInput]::Key($taskMain,35,$true)
    [PushSmokeInput]::Type($taskMain,$Value)
}

function Open-Rollback {
    [PushSmokeInput]::ControlAltKey($taskMain,90)
    Wait-Rejected { (Find-Rejected 'Rollback Changes') -ne [IntPtr]::Zero }
    return (Find-Rejected 'Rollback Changes')
}

try {
    Start-Rejected 'worktree-edit' -FileLog
    [PushSmokeInput]::Click($taskMain,160,160)
    Wait-Rejected { (Read-RejectedLog).Contains('STATE kind=Diff ') }
    Capture-Rejected '01-editable-after.png' $taskMain
    Replace-FirstLine 550 'ignored'
    Wait-Rejected { (Read-RejectedLog).Contains('EDITOR_INPUT focused=true read_only=true') }
    if ([IO.File]::ReadAllText($active) -ne "edit`n") { throw 'Editing the base changed the working file.' }
    Replace-FirstLine 1120 'base'
    Wait-Rejected { [IO.File]::ReadAllText($active) -eq "base`n" }
    Wait-Rejected { (Read-RejectedLog) -match 'STATE kind=Status .*changes=\["b-added.txt", "c-delete.txt", "d-delete.txt"\]' }
    Capture-Rejected '02-clean-file-removed.png' $taskMain
    [PushSmokeInput]::Key($taskMain,90,$false,$true)
    Wait-Rejected { [IO.File]::ReadAllText($active) -eq "edit`n" }
    Wait-Rejected { (Read-RejectedLog) -match 'STATE kind=Status .*changes=\["a-active.txt", "b-added.txt", "c-delete.txt", "d-delete.txt"\]' }

    $arrows = [regex]::Matches((Read-RejectedLog), 'EDITOR_DIFF_ACTION index=0 x=([\d.]+) y=([\d.]+)')
    if ($arrows.Count -eq 0) { throw 'The editable diff has no revert arrow.' }
    $arrow = $arrows[$arrows.Count - 1]
    [PushSmokeInput]::Click($taskMain, ([int]([double]$arrow.Groups[1].Value + 7)), ([int]([double]$arrow.Groups[2].Value + 7)))
    Wait-Rejected { [IO.File]::ReadAllText($active) -eq "base`n" }
    [PushSmokeInput]::Key($taskMain,90,$false,$true)
    Wait-Rejected { [IO.File]::ReadAllText($active) -eq "edit`n" }
    Start-Sleep -Milliseconds 250

    [PushSmokeInput]::Click($taskMain,160,184)
    Start-Sleep -Milliseconds 350
    Replace-FirstLine 730 'new'
    Wait-Rejected { [IO.File]::ReadAllText($added) -eq "new`n" }
    [PushSmokeInput]::Click($taskMain,160,208)
    [PushSmokeInput]::ClickModified($taskMain,160,232,$false,$true)
    Wait-Rejected { (Read-RejectedLog) -match 'UI_CHANGE cursor=Some\(File\("d-delete.txt"\)\) selected=2' }
    [PushSmokeInput]::Key($taskMain,46)
    Wait-Rejected { (Find-Rejected 'Warning') -ne [IntPtr]::Zero }
    $prompt=Find-Rejected 'Warning'
    if (![WorktreeEditControls]::ClickButton($prompt,'Cancel')) { throw 'The Delete confirmation has no Cancel button.' }
    Wait-Rejected { ![PushSmokeInput]::IsWindow($prompt) }
    if (!(Test-Path -LiteralPath $deleteA) -or !(Test-Path -LiteralPath $deleteB)) { throw 'Cancel deleted a file.' }
    [PushSmokeInput]::Key($taskMain,46)
    Wait-Rejected { (Find-Rejected 'Warning') -ne [IntPtr]::Zero }
    $prompt=Find-Rejected 'Warning'
    if (![WorktreeEditControls]::ClickButton($prompt,'Delete')) { throw 'The Delete confirmation has no Delete button.' }
    Wait-Rejected { !(Test-Path -LiteralPath $deleteA) -and !(Test-Path -LiteralPath $deleteB) }
    if ((Test-RejectedGit $taskRepo @('write-tree')) -ne $index) { throw 'Working-tree edits changed the index.' }
    Wait-Rejected { (Read-RejectedLog).Contains('Deleted 2 files.') }

    [PushSmokeInput]::Click($taskMain,160,160)
    $dialog=Open-Rollback
    Wait-Rejected { (Read-RejectedLog).Contains('ROLLBACK ready=true') }
    Capture-Rejected '04-rollback-ready.png' $dialog
    $size=[WorktreeEditControls]::Size($dialog)
    [PushSmokeInput]::Click($dialog,($size[0]-46),($size[1]-25))
    Wait-Rejected { ![PushSmokeInput]::IsWindow($dialog) }
    $dialog=Open-Rollback
    Capture-Rejected '05-rollback-reopened.png' $dialog
    $size=[WorktreeEditControls]::Size($dialog)
    [PushSmokeInput]::Click($dialog,($size[0]-25),20)
    Wait-Rejected { ![PushSmokeInput]::IsWindow($dialog) }
    if (![PushSmokeInput]::IsWindowEnabled($taskMain)) { throw 'Closing Rollback left the owner disabled.' }

    $size=[WorktreeEditControls]::Size($taskMain)
    [PushSmokeInput]::Click($taskMain,($size[0]-70),21)
    Wait-Rejected { [WorktreeEditControls]::IsZoomed($taskMain) }
    $size=[WorktreeEditControls]::Size($taskMain)
    [PushSmokeInput]::Click($taskMain,($size[0]-70),21)
    Wait-Rejected { ![WorktreeEditControls]::IsZoomed($taskMain) }
    Capture-Rejected '03-reference-window-buttons.png' $taskMain
    $size=[WorktreeEditControls]::Size($taskMain)
    [PushSmokeInput]::Click($taskMain,($size[0]-117),21)
    Wait-Rejected { [WorktreeEditControls]::IsIconic($taskMain) }
    [void][PushSmokeInput]::SendMessageW($taskMain,0x112,[IntPtr]0xf120,[IntPtr]::Zero)
    Wait-Rejected { ![WorktreeEditControls]::IsIconic($taskMain) }
    [PushSmokeInput]::Click($taskMain,($size[0]-23),21)
    if (!$taskProcess.WaitForExit(6000)) { throw 'The main Close button did not close the window.' }

    [ordered]@{result='passed';fixture=$taskRepo;working_after_editable=$true;new_file_editable=$true;clean_file_removed=$true;undo=$true;revert_hunk=$true;delete_confirmation=$true;rollback_close=$true;window_controls=$true} |
        ConvertTo-Json | Tee-Object -FilePath (Join-Path $taskArtifacts 'result.json')
} catch {
    if($taskProcess -and !$taskProcess.HasExited){Capture-Rejected 'failure.png' $taskMain}
    throw
} finally { Stop-Rejected }
