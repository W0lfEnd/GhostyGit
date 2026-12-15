$ErrorActionPreference='Stop'
if($env:RUSTGIT_ISOLATED_DESKTOP -ne '1'){
    & (Join-Path $PSScriptRoot 'native-desktop.ps1') -TestScript $PSCommandPath -OutputPath 'artifacts/editor-tabs-native-isolated.log'
    if($LASTEXITCODE -ne 0){throw 'The isolated tab test failed. Read artifacts/editor-tabs-native-isolated.log.'}
    return
}
$taskRoot=Split-Path -Parent $PSScriptRoot
$taskRepo=Join-Path $taskRoot ('.references/editor-tabs-'+[guid]::NewGuid().ToString('N'))
$taskData=$taskRepo+'-app-data'
$taskArtifacts=Join-Path $taskRoot 'artifacts/editor-tabs-smoke'
[IO.Directory]::CreateDirectory($taskArtifacts)|Out-Null
$taskResult=Join-Path $taskArtifacts 'result.json'
[ordered]@{result='running';fixture=$taskRepo}|ConvertTo-Json|Set-Content -LiteralPath $taskResult
& python (Join-Path $PSScriptRoot 'create-fixture.py') $taskRepo
if($LASTEXITCODE -ne 0){throw 'Cannot create the editor fixture.'}
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')
function Last-Editor([string]$Pattern){
    $matches=[regex]::Matches((Read-RejectedLog),$Pattern)
    if($matches.Count){return $matches[-1]}
    return $null
}
function Wait-EditorActive([int]$Id){Wait-Rejected { (Last-Editor 'EDITOR active=(\d+) ').Groups[1].Value -eq "$Id" };Start-Sleep -Milliseconds 80}
function Editor-Bounds([int]$Id){
    $match=Last-Editor "EDITOR_TAB id=$Id x=([\d.]+) y=([\d.]+) width=([\d.]+) height=([\d.]+)"
    if(-not $match){throw "No bounds for editor tab $Id."}
    return [int[]]@(1,2,3,4|ForEach-Object {[math]::Round([double]$match.Groups[$_].Value)})
}
function Click-Tab([int]$Id){
    $area=Editor-Bounds $Id
    [PushSmokeInput]::Click($taskMain,($area[0]+20),($area[1]+$area[3]/2))
    Wait-EditorActive $Id
}
function Close-TabMouse([int]$Id){
    $area=Editor-Bounds $Id
    [PushSmokeInput]::Click($taskMain,($area[0]+$area[2]-16),($area[1]+$area[3]/2))
}
function Close-WorkingPreview {
    $log = Read-RejectedLog
    if ($log.LastIndexOf('EDITOR active=18446744073709551614 ') -le $log.LastIndexOf('EDITOR closed id=18446744073709551614 ')) { return }
    $area = [regex]::Matches($log, 'EDITOR_TAB id=18446744073709551614 x=([0-9.]+) y=([0-9.]+) width=([0-9.]+) height=([0-9.]+)')[-1]
    [PushSmokeInput]::Click($taskMain, ([int]([double]$area.Groups[1].Value + [double]$area.Groups[3].Value - 16)), ([int]([double]$area.Groups[2].Value + 13)))
    Wait-Rejected { (Read-RejectedLog).LastIndexOf('EDITOR closed id=18446744073709551614 ') -ge $log.Length }
}
function Drag-Tab([int]$From,[int]$To){
    $source=Editor-Bounds $From
    $target=Editor-Bounds $To
    $sx=$source[0]+25;$sy=$source[1]+$source[3]/2
    $tx=$target[0]+25;$ty=$target[1]+$target[3]/2
    $position=[IntPtr]($sx+($sy -shl 16))
    [void][PushSmokeInput]::SendMessageW($taskMain,0x200,[IntPtr]::Zero,$position)
    [void][PushSmokeInput]::SendMessageW($taskMain,0x201,[IntPtr]1,$position)
    for($step=1;$step -le 8;$step++){
        $x=[int]($sx+($tx-$sx)*$step/8);$y=[int]($sy+($ty-$sy)*$step/8)
        [void][PushSmokeInput]::SendMessageW($taskMain,0x200,[IntPtr]1,[IntPtr]($x+($y -shl 16)))
        Start-Sleep -Milliseconds 60
    }
    [void][PushSmokeInput]::SendMessageW($taskMain,0x202,[IntPtr]::Zero,[IntPtr]($tx+($ty -shl 16)))
}
try {
    $taskMainPath=Join-Path $taskRepo 'src/main.rs'
    $taskReadmePath=Join-Path $taskRepo 'README.md'
    $taskMainOriginal=[IO.File]::ReadAllText($taskMainPath).Replace("`r`n","`n")
    [IO.File]::WriteAllText($taskMainPath,$taskMainOriginal.Replace("`n","`r`n"),[Text.UTF8Encoding]::new($true))
    $taskReadmeOriginal=[IO.File]::ReadAllText($taskReadmePath)
    $taskIndex=[Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index')))
    $taskHead=Test-RejectedGit $taskRepo @('rev-parse','HEAD')
    Start-Rejected 'editor-tabs'
    $taskClientId=$taskProcess.Id
    [ordered]@{result='running';fixture=$taskRepo;process_id=$taskClientId}|ConvertTo-Json|Set-Content -LiteralPath $taskResult
    [PushSmokeInput]::Click($taskMain,165,160)
    [PushSmokeInput]::Keys($taskMain,[int[]]@(115))
    Wait-EditorActive 1
    Close-WorkingPreview
    [PushSmokeInput]::Key($taskMain,35,$false,$true)
    [PushSmokeInput]::Type($taskMain,'// збережено')
    [PushSmokeInput]::Keys($taskMain,[int[]]@(13,9))
    [PushSmokeInput]::Type($taskMain,'// indent')
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR changed id=1 dirty=true')}
    [PushSmokeInput]::Key($taskMain,83,$false,$true)
    $taskExpected=$taskMainOriginal+"// збережено`n    // indent"
    Wait-Rejected {((Read-RejectedText $taskMainPath) -replace "`r`n","`n") -eq $taskExpected}
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR saved id=1 dirty=false')}
    $taskBytes=[IO.File]::ReadAllBytes($taskMainPath)
    if($taskBytes[0] -ne 239 -or $taskBytes[1] -ne 187 -or $taskBytes[2] -ne 191){throw 'Saving removed the UTF-8 BOM.'}
    if([Text.Encoding]::UTF8.GetString($taskBytes) -match '(?<!\r)\n'){throw 'Saving changed CRLF to LF.'}
    Capture-Rejected '01-file-edited-and-saved.png' $taskMain
    # Cursor movement starts a new Undo group independently of test speed.
    [PushSmokeInput]::Key($taskMain,36,$false,$true)
    [PushSmokeInput]::Key($taskMain,35,$false,$true)
    [PushSmokeInput]::Type($taskMain,'!')
    [PushSmokeInput]::Key($taskMain,90,$false,$true)
    Wait-Rejected {(Last-Editor 'EDITOR changed id=1 dirty=(true|false)').Groups[1].Value -eq 'false'}
    [PushSmokeInput]::Key($taskMain,89,$false,$true)
    Wait-Rejected {(Last-Editor 'EDITOR changed id=1 dirty=(true|false)').Groups[1].Value -eq 'true'}
    [PushSmokeInput]::Key($taskMain,90,$false,$true)
    Wait-Rejected {(Last-Editor 'EDITOR changed id=1 dirty=(true|false)').Groups[1].Value -eq 'false'}

    # Keep a draft in the first file while the second file has focus.
    [PushSmokeInput]::Type($taskMain,' + retained')
    [PushSmokeInput]::Click($taskMain,165,186)
    [PushSmokeInput]::Keys($taskMain,[int[]]@(115))
    Wait-EditorActive 2
    Close-WorkingPreview
    [PushSmokeInput]::Key($taskMain,35,$false,$true)
    [PushSmokeInput]::Type($taskMain,'unsaved README')
    [PushSmokeInput]::Click($taskMain,165,160)
    [PushSmokeInput]::Keys($taskMain,[int[]]@(115))
    Wait-EditorActive 1
    Close-WorkingPreview
    Click-Tab 2
    [PushSmokeInput]::Key($taskMain,9,$false,$true)
    Wait-EditorActive 0
    [PushSmokeInput]::Key($taskMain,9,$false,$true)
    Wait-EditorActive 1
    [PushSmokeInput]::Key($taskMain,83,$false,$true)
    $taskExpected+=' + retained'
    Wait-Rejected {((Read-RejectedText $taskMainPath) -replace "`r`n","`n") -eq $taskExpected}
    Click-Tab 2
    Capture-Rejected '02-two-tabs-retain-drafts.png' $taskMain

    # A real drag uses only messages to this process's main window.
    Drag-Tab 2 1
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR reordered order=[0, 2, 1]')}
    Capture-Rejected '03-tabs-reordered.png' $taskMain
    $taskProcess.Refresh()
    $taskCpuBefore=$taskProcess.TotalProcessorTime.TotalMilliseconds
    Start-Sleep -Seconds 3
    $taskProcess.Refresh()
    $taskIdleCpu=[math]::Round($taskProcess.TotalProcessorTime.TotalMilliseconds-$taskCpuBefore,2)
    $taskWorking=[math]::Round($taskProcess.WorkingSet64/1MB,2)
    $taskPrivate=[math]::Round($taskProcess.PrivateMemorySize64/1MB,2)
    if($taskIdleCpu -gt 125){throw "The editor used $taskIdleCpu ms of CPU during three idle seconds."}
    Close-TabMouse 1
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR closed id=1 order=[0, 2]')}
    Click-Tab 2
    [PushSmokeInput]::Type($taskMain,' + closed draft')
    Capture-Rejected '03b-dirty-tab-close-target.png' $taskMain
    Close-TabMouse 2
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR closed id=2 order=[0]')}
    if((Read-RejectedLog).Contains('EDITOR confirm ')){throw 'Closing a tab showed a save question.'}
    if([IO.File]::ReadAllText($taskReadmePath).Contains(' + closed draft')){throw 'Closing a tab saved its draft prematurely.'}
    Capture-Rejected '04-closed-draft-cached.png' $taskMain
    [PushSmokeInput]::Click($taskMain,165,186)
    Start-Sleep -Milliseconds 100
    [PushSmokeInput]::Keys($taskMain,[int[]]@(115))
    Wait-EditorActive 2
    if(-not (Read-RejectedLog).Contains('EDITOR reopened id=2')){throw 'Reopening lost the cached editor.'}
    Close-WorkingPreview

    # External edits open a conflict question for the retained draft.
    [IO.File]::WriteAllText($taskReadmePath,"external README`n")
    Wait-Rejected {(Find-Rejected 'File Cache Conflict') -ne [IntPtr]::Zero -and -not [PushSmokeInput]::IsWindowEnabled($taskMain)}
    Capture-Rejected '05-native-file-conflict.png' (Find-Rejected 'File Cache Conflict')
    [PushSmokeInput]::Keys((Find-Rejected 'File Cache Conflict'),[int[]]@(27))
    Wait-Rejected {(Find-Rejected 'File Cache Conflict') -eq [IntPtr]::Zero -and [PushSmokeInput]::IsWindowEnabled($taskMain)}
    if([IO.File]::ReadAllText($taskReadmePath) -ne "external README`n"){throw 'The editor overwrote external changes.'}
    [IO.File]::WriteAllText($taskReadmePath,"latest external README`n")
    Wait-Rejected {(Find-Rejected 'File Cache Conflict') -ne [IntPtr]::Zero}
    [PushSmokeInput]::Keys((Find-Rejected 'File Cache Conflict'),[int[]]@(13))
    Wait-Rejected {(Find-Rejected 'File Cache Conflict') -eq [IntPtr]::Zero -and [PushSmokeInput]::IsWindowEnabled($taskMain)}
    Start-Sleep -Milliseconds 200
    [PushSmokeInput]::Key($taskMain,115,$false,$true)
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR closed id=2 order=[0]')}

    # Open an editable file from the Project tree, not from Changes.
    [PushSmokeInput]::Click($taskMain,19,103)
    Wait-Rejected {(Read-RejectedLog).Contains('PROJECT directory=""')}
    [PushSmokeInput]::Keys($taskMain,[int[]]@(40,13))
    Wait-Rejected {(Read-RejectedLog).Contains('PROJECT directory="src"')}
    [PushSmokeInput]::Keys($taskMain,[int[]]@(40,40,13))
    Wait-EditorActive 1
    [PushSmokeInput]::Key($taskMain,35,$false,$true)
    [PushSmokeInput]::Type($taskMain,' + window close')
    [void][PushSmokeInput]::SendMessageW($taskMain,0x10,[IntPtr]::Zero,[IntPtr]::Zero)
    if(-not $taskProcess.WaitForExit(10000)){throw 'Save did not close the window.'}
    if($taskProcess.ExitCode -ne 0){throw 'The client failed during Save and Close.'}
    Start-Sleep -Milliseconds 300
    $taskChildren=@(Get-CimInstance Win32_Process -Filter "ParentProcessId=$taskClientId")
    if($taskChildren.Count){throw 'Save and Close left a child process running.'}
    if(-not $taskCopy.Wait(5000)){throw 'Save and Close left the diagnostic pipe open.'}
    $taskExpected+=' + window close'
    if([IO.File]::ReadAllText($taskMainPath).Replace("`r`n","`n") -ne $taskExpected){throw 'Save and Close lost the file draft.'}
    if([IO.File]::ReadAllText($taskReadmePath) -ne "latest external README`n"){throw 'Discard changed the external file.'}
    if([Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index'))) -ne $taskIndex){throw 'Editing changed the index.'}
    if((Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $taskHead){throw 'Editing changed HEAD.'}
    [ordered]@{result='passed';fixture=$taskRepo;editable_source=$true;project_tree=$true;ctrl_s=$true;utf8_bom=$true;crlf=$true;indent=$true;undo_redo=$true;drafts_survive_switching=$true;reopen_reuses_tab=$true;keyboard_tab_switch=$true;mouse_tab_switch=$true;mouse_drag_reorder=$true;mouse_close=$true;ctrl_f4=$true;closed_document_cache=$true;close_without_save_question=$true;external_conflict_keeps_memory=$true;save_on_window_close=$true;index_and_head_preserved=$true;idle_cpu_ms=$taskIdleCpu;working_set_mib=$taskWorking;private_memory_mib=$taskPrivate}|ConvertTo-Json|Tee-Object -FilePath $taskResult
} catch {
    if($taskProcess -and -not $taskProcess.HasExited){Capture-Rejected 'failure.png' $taskMain}
    [ordered]@{result='failed';fixture=$taskRepo;error=$_.Exception.Message}|ConvertTo-Json|Set-Content -LiteralPath $taskResult
    throw
} finally {
    if($taskProcess -and $taskProcess.HasExited -and -not $taskCopy.IsCompleted){
        Get-CimInstance Win32_Process -Filter "ParentProcessId=$taskClientId AND Name='git.exe'" | ForEach-Object {Stop-Process -Id $_.ProcessId -ErrorAction SilentlyContinue}
    }
    Stop-Rejected
}
