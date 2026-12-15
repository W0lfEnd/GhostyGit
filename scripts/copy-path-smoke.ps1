$ErrorActionPreference='Stop'
if([Threading.Thread]::CurrentThread.ApartmentState -ne 'STA'){throw 'Run this test through pwsh -STA.'}
Add-Type -AssemblyName System.Windows.Forms
Add-Type @'
using System.Runtime.InteropServices;
public static class CopyClipboardSequence {
 [DllImport("user32.dll")] public static extern uint GetClipboardSequenceNumber();
 [DllImport("user32.dll")] public static extern int GetKeyboardLayoutList(int count,System.IntPtr[] layouts);
 [DllImport("user32.dll")] public static extern System.IntPtr GetKeyboardLayout(uint thread);
}
'@
$taskRoot=Split-Path -Parent $PSScriptRoot
$taskRepo=Join-Path $taskRoot ('.references/copy-path-'+[guid]::NewGuid().ToString('N'))
$taskData=$taskRepo+'-app-data'
$taskArtifacts=Join-Path $taskRoot 'artifacts/copy-path-smoke'
[IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
$taskResult=Join-Path $taskArtifacts 'result.json'
[ordered]@{result='running';fixture=$taskRepo} | ConvertTo-Json | Set-Content -LiteralPath $taskResult
& python (Join-Path $PSScriptRoot 'create-fixture.py') $taskRepo
if($LASTEXITCODE -ne 0){throw 'Cannot create the Copy fixture.'}
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')
$taskSavedClipboard=[Windows.Forms.DataObject]::new()
$taskSavedResources=[Collections.Generic.List[IDisposable]]::new()
$taskOriginalClipboard=[Windows.Forms.Clipboard]::GetDataObject()
$taskClipboardEmpty=$null -eq $taskOriginalClipboard
if($taskOriginalClipboard){
    foreach($format in $taskOriginalClipboard.GetFormats($false)){
        $value=$taskOriginalClipboard.GetData($format,$false)
        if($null -eq $value){continue}
        if($value -is [IO.MemoryStream]){$value=[IO.MemoryStream]::new($value.ToArray());$taskSavedResources.Add($value)}
        elseif($value -is [ICloneable]){$value=$value.Clone();if($value -is [IDisposable]){$taskSavedResources.Add($value)}}
        $taskSavedClipboard.SetData($format,$false,$value)
    }
}
$taskOwnedSequence=[CopyClipboardSequence]::GetClipboardSequenceNumber()
$taskClipboardChanged=$false
function Count-Copy([string]$Pattern){return [regex]::Matches((Read-RejectedLog),$Pattern).Count}
function Copy-Handle {return Find-Rejected 'Copy'}
function Assert-CopyChecks([int]$Start,[int]$Expected){
    $events=[regex]::Matches((Read-RejectedLog).Substring($Start),'UI_CHANGE [^\r\n]* checked=(\d+) ')
    foreach($event in $events){
        if([int]$event.Groups[1].Value -ne $Expected){throw 'Copy changed the commit checkboxes.'}
    }
}
function Wait-CopyClosed {
    Wait-Rejected {(Copy-Handle) -eq [IntPtr]::Zero}
    Start-Sleep -Milliseconds 120
    Assert-CopyChecks $taskCopyStart $taskCopyChecked
}
function Open-Copy([int]$Y,[int]$Files){
    $log=Read-RejectedLog
    $checked=[regex]::Matches($log,'UI_CHANGE [^\r\n]* checked=(\d+) ')
    if(-not $checked.Count){throw 'The commit checkbox state is unavailable.'}
    $script:taskCopyStart=$log.Length
    $script:taskCopyChecked=[int]$checked[-1].Groups[1].Value
    $before=Count-Copy "COPY_POPUP opened files=$Files entries=4"
    [PushSmokeInput]::RightClick($taskMain,165,$Y)
    Start-Sleep -Milliseconds 120
    [PushSmokeInput]::Keys($taskMain,[int[]]@(36,40,40,40,40,13))
    Wait-Rejected {(Copy-Handle) -ne [IntPtr]::Zero -and (Count-Copy "COPY_POPUP opened files=$Files entries=4") -gt $before}
    $handle=Copy-Handle
    if(-not [PushSmokeInput]::IsWindowEnabled($taskMain) -or [PushSmokeInput]::GetWindow($handle,4) -ne $taskMain){throw 'The Copy popup has the wrong native ownership.'}
    Start-Sleep -Milliseconds 120
    Assert-CopyChecks $taskCopyStart $taskCopyChecked
}
function Clipboard-Is([string]$Expected){
    Wait-Rejected {[Windows.Forms.Clipboard]::GetText() -ceq $Expected}
    $script:taskOwnedSequence=[CopyClipboardSequence]::GetClipboardSequenceNumber()
    $script:taskClipboardChanged=$true
}
try {
    $taskHead=Test-RejectedGit $taskRepo @('rev-parse','HEAD')
    $null=Test-RejectedGit $taskRepo @('status','--porcelain')
    $taskIndex=[Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index')))
    $taskMainBefore=[IO.File]::ReadAllBytes((Join-Path $taskRepo 'src/main.rs'))
    $taskReadmeBefore=[IO.File]::ReadAllBytes((Join-Path $taskRepo 'README.md'))
    Start-Rejected 'copy-path'
    [PushSmokeInput]::Click($taskMain,165,160)
    $before=Count-Copy 'COPY_PATH format=Absolute files=1 '
    [PushSmokeInput]::Key($taskMain,67,$true,$true)
    Wait-Rejected {(Count-Copy 'COPY_PATH format=Absolute files=1 ') -gt $before}
    Clipboard-Is (Join-Path $taskRepo 'src/main.rs')
    Open-Copy 160 1
    Capture-Rejected '01-copy-popup.png' (Copy-Handle)
    [PushSmokeInput]::Click((Copy-Handle),90,75)
    Wait-CopyClosed
    Clipboard-Is 'main.rs'
    # Escape does not copy, and focus returns to the Changes tree.
    Open-Copy 160 1
    $before=[CopyClipboardSequence]::GetClipboardSequenceNumber()
    [PushSmokeInput]::Keys((Copy-Handle),[int[]]@(27))
    Wait-CopyClosed
    if([CopyClipboardSequence]::GetClipboardSequenceNumber() -ne $before){throw 'Escape changed the clipboard.'}
    [PushSmokeInput]::Keys($taskMain,[int[]]@(32))
    Wait-Rejected {(Read-RejectedLog).Contains('selected=1 checked=1 ')}
    [PushSmokeInput]::Keys($taskMain,[int[]]@(32))
    [PushSmokeInput]::ClickModified($taskMain,165,186,$false,$true)
    Wait-Rejected {(Read-RejectedLog).Contains('selected=2 checked=2 ')}
    $expected=@(((Join-Path $taskRepo 'src/main.rs')+"`n"+(Join-Path $taskRepo 'README.md')),"main.rs`nREADME.md","src/main.rs`nREADME.md","src/main.rs`nREADME.md")
    foreach($index in 0..3){
        Open-Copy 186 2
        Capture-Rejected ("02-multiple-$index.png") (Copy-Handle)
        $keys=[Collections.Generic.List[int]]::new();$keys.Add(36);for($step=0;$step -lt $index;$step++){$keys.Add(40)};$keys.Add(13)
        [PushSmokeInput]::Keys((Copy-Handle),$keys.ToArray())
        Wait-CopyClosed
        Clipboard-Is $expected[$index]
    }
    # Type a search through real key events, then choose the remaining item.
    Open-Copy 186 2
    $taskPopup=Copy-Handle
    $taskPopupPid=0u;$taskPopupThread=[PushSmokeInput]::GetWindowThreadProcessId($taskPopup,[ref]$taskPopupPid)
    if($taskPopupPid -ne $taskProcess.Id){throw 'The Copy input window changed.'}
    $taskLayout=[CopyClipboardSequence]::GetKeyboardLayout($taskPopupThread)
    $taskLayouts=[IntPtr[]]::new([CopyClipboardSequence]::GetKeyboardLayoutList(0,$null))
    [void][CopyClipboardSequence]::GetKeyboardLayoutList($taskLayouts.Length,$taskLayouts)
    $taskEnglish=$taskLayouts | Where-Object {($_.ToInt64() -band 0x3ff) -eq 9} | Select-Object -First 1
    if($null -eq $taskEnglish){throw 'The native test needs an installed English keyboard layout.'}
    try {
        [void][PushSmokeInput]::SendMessageW($taskPopup,0x50,[IntPtr]::Zero,$taskEnglish)
        [PushSmokeInput]::Keys($taskPopup,[int[]]@(82,69,80,79))
    } finally {[void][PushSmokeInput]::SendMessageW($taskPopup,0x50,[IntPtr]::Zero,$taskLayout)}
    Wait-Rejected {(Read-RejectedLog).Contains('COPY_POPUP search="repo" rows=1')}
    Capture-Rejected '03-filtered-popup.png' (Copy-Handle)
    [PushSmokeInput]::Keys((Copy-Handle),[int[]]@(13))
    Wait-CopyClosed
    Clipboard-Is "src/main.rs`nREADME.md"
    if([Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index'))) -ne $taskIndex){throw 'Copy changed the Git index.'}
    foreach($entry in @(@('src/main.rs',$taskMainBefore),@('README.md',$taskReadmeBefore))){if([Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo $entry[0]))) -ne [Convert]::ToBase64String($entry[1])){throw 'Copy changed a working file.'}}
    # Missing selected files are omitted, as in the reference VIRTUAL_FILE_ARRAY.
    $before=Count-Copy 'STATE kind=Status'
    Remove-Item -LiteralPath (Join-Path $taskRepo 'src/main.rs')
    Wait-Rejected {(Count-Copy 'STATE kind=Status') -gt $before}
    Open-Copy 186 1
    Capture-Rejected '04-missing-file-omitted.png' (Copy-Handle)
    [PushSmokeInput]::Keys((Copy-Handle),[int[]]@(35,13))
    Wait-CopyClosed
    Clipboard-Is 'README.md'
    if((Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $taskHead){throw 'Copy changed HEAD.'}
    $taskProcess.Refresh();$cpu=$taskProcess.TotalProcessorTime.TotalMilliseconds;$reads=Count-Copy 'STATE kind='
    Start-Sleep -Seconds 3
    $taskProcess.Refresh()
    if((Count-Copy 'STATE kind=') -ne $reads){throw 'The idle client repeated reads.'}
    $idleCpu=$taskProcess.TotalProcessorTime.TotalMilliseconds-$cpu;$working=[math]::Round($taskProcess.WorkingSet64/1MB,2);$private=[math]::Round($taskProcess.PrivateMemorySize64/1MB,2)
    $taskPopupMemory=[Collections.Generic.List[object]]::new()
    for($round=1;$round -le 30;$round++){
        Open-Copy 186 1
        [PushSmokeInput]::Keys((Copy-Handle),[int[]]@(27))
        Wait-CopyClosed
        if($round % 5 -eq 0){
            $taskProcess.Refresh()
            $taskPopupMemory.Add([ordered]@{openings=$round;working_set_mib=[math]::Round($taskProcess.WorkingSet64/1MB,2);private_memory_mib=[math]::Round($taskProcess.PrivateMemorySize64/1MB,2)})
        }
    }
    $taskLateGrowth=[math]::Round($taskPopupMemory[-1].private_memory_mib-$taskPopupMemory[-3].private_memory_mib,2)
    if($taskLateGrowth -gt 8){throw "Copy popup memory did not settle: $taskLateGrowth MiB in the last ten openings."}
    Open-Copy 186 1
    [void][PushSmokeInput]::SendMessageW($taskMain,0x10,[IntPtr]::Zero,[IntPtr]::Zero)
    if(-not $taskProcess.WaitForExit(5000)){throw 'The owner did not close its Copy popup.'}
    if($taskProcess.ExitCode -ne 0){throw 'The client failed while closing its Copy popup.'}
    [ordered]@{result='passed';fixture=$taskRepo; absolute_shortcut=$true; popup_native_owner=$true; mouse_copy=$true; escape_preserves_clipboard=$true; focus_restored=$true; four_formats=$true; multiple_files_in_tree_order=$true; search=$true; enter_keeps_commit_checks=$true; missing_files_omitted=$true; index_and_files_preserved=$true; head_preserved=$true; owner_close=$true; idle_cpu_ms=$idleCpu;working_set_mib=$working;private_memory_mib=$private;popup_memory_samples=$taskPopupMemory;late_private_growth_mib=$taskLateGrowth} | ConvertTo-Json -Depth 4 | Tee-Object -FilePath $taskResult
} catch {
    if($taskProcess -and -not $taskProcess.HasExited){Capture-Rejected 'failure.png' $taskMain;if((Copy-Handle) -ne [IntPtr]::Zero){Capture-Rejected 'failure-popup.png' (Copy-Handle)}}
    [ordered]@{result='failed';fixture=$taskRepo;error=$_.Exception.Message}|ConvertTo-Json|Set-Content -LiteralPath $taskResult
    throw
} finally {
    if($taskProcess -and -not $taskProcess.HasExited -and (Copy-Handle) -ne [IntPtr]::Zero){[PushSmokeInput]::Keys((Copy-Handle),[int[]]@(27,27));Start-Sleep -Milliseconds 150}
    Stop-Rejected
    if($taskClipboardChanged -and [CopyClipboardSequence]::GetClipboardSequenceNumber() -eq $taskOwnedSequence){
        if($taskClipboardEmpty){[Windows.Forms.Clipboard]::Clear()}else{[Windows.Forms.Clipboard]::SetDataObject($taskSavedClipboard,$true,10,100)}
    }
    foreach($resource in $taskSavedResources){$resource.Dispose()}
}
