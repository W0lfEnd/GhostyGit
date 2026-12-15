$ErrorActionPreference='Stop'
if($env:RUSTGIT_ISOLATED_DESKTOP -ne '1'){
    & (Join-Path $PSScriptRoot 'native-desktop.ps1') -TestScript $PSCommandPath -OutputPath 'artifacts/clipboard-diff-native-isolated.log'
    if($LASTEXITCODE -ne 0){throw 'The isolated clipboard test failed. Read artifacts/clipboard-diff-native-isolated.log.'}
    return
}
$taskRoot=Split-Path -Parent $PSScriptRoot
$taskRepo=Join-Path $taskRoot ('.references/clipboard-diff-'+[guid]::NewGuid().ToString('N'))
$taskData=$taskRepo+'-app-data'
$artifactName=$env:RUSTGIT_CLIPBOARD_TEST_ARTIFACT_NAME
if(-not $artifactName){$artifactName='clipboard-diff-smoke'}
if($artifactName -notmatch '^clipboard[-a-zA-Z0-9]*$'){throw 'The clipboard artifact name must be a single clipboard directory name.'}
$taskArtifacts=Join-Path $taskRoot ('artifacts/'+$artifactName)
$taskExecutable=$env:RUSTGIT_CLIPBOARD_TEST_EXECUTABLE
if(-not $taskExecutable){$taskExecutable=Join-Path $taskRoot 'artifacts/clipboard-test-bin/ghostygit.exe'}
$taskExecutable=[IO.Path]::GetFullPath($taskExecutable)
if(-not $taskExecutable.StartsWith((Join-Path $taskRoot 'artifacts')+[IO.Path]::DirectorySeparatorChar,[StringComparison]::OrdinalIgnoreCase) -or -not (Test-Path -LiteralPath $taskExecutable -PathType Leaf)){throw 'The clipboard test executable must exist inside workspace artifacts.'}
$executableHash=(Get-FileHash -LiteralPath $taskExecutable).Hash
[IO.Directory]::CreateDirectory($taskArtifacts)|Out-Null
[IO.Directory]::CreateDirectory($taskData)|Out-Null
$taskResult=Join-Path $taskArtifacts 'result.json'
[ordered]@{result='running';fixture=$taskRepo}|ConvertTo-Json|Set-Content -LiteralPath $taskResult
$env:RUSTGIT_TEST_CLIPBOARD_FILE=Join-Path $taskData 'clipboard.txt'
$clipboardText="clipboard γ`n"
$clipboardSource="clipboard γ`r`n"
[IO.File]::WriteAllText($env:RUSTGIT_TEST_CLIPBOARD_FILE,$clipboardSource)
& python (Join-Path $PSScriptRoot 'create-fixture.py') $taskRepo
if($LASTEXITCODE -ne 0){throw 'Cannot create the clipboard fixture.'}
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class ClipboardMemory {
 [DllImport("user32.dll")] public static extern uint GetGuiResources(IntPtr process,uint flags);
}
'@
function Clipboard-Count([string]$Text){return [regex]::Matches((Read-RejectedLog),[regex]::Escape($Text)).Count}
function Clipboard-Pane([IntPtr]$Handle,[bool]$Right){
    $events=[regex]::Matches((Read-RejectedLog),"EDITOR_GUTTER x=([-\d.]+) y=([-\d.]+) width=([-\d.]+) line_height=([-\d.]+) first_row=(\d+) first_y=([-\d.]+) rows=\d+ shaped=\d+ text_x=([-\d.]+) hwnd=$($Handle.ToInt64())\b")
    $found=@($events|Where-Object {($Right -and [double]$_.Groups[1].Value -gt 300) -or (-not $Right -and [double]$_.Groups[1].Value -lt 100)})
    if(-not $found.Count){return $null}
    $g=$found[-1].Groups
    return [pscustomobject]@{x=[int][double]$g[7].Value+24;y=[int][double]$g[2].Value+11;first=[int]$g[5].Value}
}
function Clipboard-Hash([string]$Text){return [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($Text))).ToLowerInvariant()}
function Clipboard-Expect([IntPtr]$Handle,[string]$Left,[string]$Right){
    $leftHash=Clipboard-Hash $Left;$rightHash=Clipboard-Hash $Right
    Wait-Rejected {
        $log=Read-RejectedLog
        $left=[regex]::Matches($log,"EDITOR_CLIPBOARD text hwnd=$($Handle.ToInt64()) side=0 bytes=\d+ sha256=([a-f0-9]+)")
        $right=[regex]::Matches($log,"EDITOR_CLIPBOARD text hwnd=$($Handle.ToInt64()) side=1 bytes=\d+ sha256=([a-f0-9]+)")
        $left.Count -gt 0 -and $right.Count -gt 0 -and $left[-1].Groups[1].Value -eq $leftHash -and $right[-1].Groups[1].Value -eq $rightHash
    }
    Start-Sleep -Milliseconds 100
}
function Clipboard-Menu([IntPtr]$Handle,[bool]$Right,[int]$Row=0){
    $pane=Clipboard-Pane $Handle $Right
    $before=Clipboard-Count 'EDITOR_DIFF_MENU row=0 '
    [PushSmokeInput]::RightClick($Handle,$pane.x,$pane.y+22*$Row)
    Wait-Rejected {(Find-Rejected 'Diff Context') -ne [IntPtr]::Zero -and (Clipboard-Count 'EDITOR_DIFF_MENU row=0 ') -gt $before}
    Start-Sleep -Milliseconds 150
    return Find-Rejected 'Diff Context'
}
function Clipboard-Choose([IntPtr]$Menu,[int]$Row){
    $y=6+24*$Row+12
    if($Row -ge 2){$y+=9};if($Row -ge 3){$y+=9}
    [PushSmokeInput]::Click($Menu,135,$y)
    Wait-Rejected {-not [PushSmokeInput]::IsWindow($Menu)}
    Start-Sleep -Milliseconds 100
}
function Clipboard-Open([IntPtr]$Parent,[bool]$Right,[string]$Title,[int]$Row=0){
    Clipboard-Choose (Clipboard-Menu $Parent $Right $Row) 2
    Wait-Rejected {[PushSmokeInput]::FindOwned($taskProcess.Id,$Title,$Parent) -ne [IntPtr]::Zero}
    $handle=[PushSmokeInput]::FindOwned($taskProcess.Id,$Title,$Parent)
    Wait-Rejected {-not [PushSmokeInput]::IsWindowEnabled($Parent) -and [PushSmokeInput]::GetWindow($handle,4) -eq $Parent -and (Clipboard-Pane $handle $true) -and (Clipboard-Pane $handle $false)}
    return $handle
}
function Clipboard-Focus([IntPtr]$Handle,[bool]$Right){
    $pane=Clipboard-Pane $Handle $Right
    [PushSmokeInput]::Click($Handle,$pane.x,$pane.y)
}
function Clipboard-Close([IntPtr]$Handle,[IntPtr]$Parent){
    [PushSmokeInput]::Key($Handle,27)
    Wait-Rejected {-not [PushSmokeInput]::IsWindow($Handle) -and [PushSmokeInput]::IsWindowEnabled($Parent)}
}
function Clipboard-Memory([string]$Stage){
    $taskProcess.Refresh()
    return [ordered]@{stage=$Stage;working_set_mib=[math]::Round($taskProcess.WorkingSet64/1MB,2);private_memory_mib=[math]::Round($taskProcess.PrivateMemorySize64/1MB,2);handles=$taskProcess.HandleCount;threads=$taskProcess.Threads.Count;gdi_objects=[ClipboardMemory]::GetGuiResources($taskProcess.Handle,0);user_objects=[ClipboardMemory]::GetGuiResources($taskProcess.Handle,1)}
}
try {
    $taskMainPath=Join-Path $taskRepo 'src/main.rs'
    $disk="header`ndisk α`nmiddle`ndisk β`ntail`n"
    $memory="header`nmemory α`nmiddle`nmemory β`ntail`n"
    $draft=$memory+'!'
    [IO.File]::WriteAllText($taskMainPath,$memory)
    $index=[Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index')))
    $head=Test-RejectedGit $taskRepo @('rev-parse','HEAD')
    Start-Rejected 'clipboard-diff' $taskExecutable
    if(-not (Read-RejectedLog).Contains('CLIPBOARD test_provider=enabled gpui_test_support=false')){throw 'This test requires native-tests without GPUI test-support.'}
    [PushSmokeInput]::Click($taskMain,165,160)
    [PushSmokeInput]::Key($taskMain,115)
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR_INPUT focused=true read_only=false')}
    [PushSmokeInput]::Key($taskMain,35,$false,$true)
    [PushSmokeInput]::Type($taskMain,'!')
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR changed id=1 dirty=true')}
    [IO.File]::WriteAllText($taskMainPath,$disk)
    $stamp=[IO.File]::GetLastWriteTimeUtc($taskMainPath)
    Wait-Rejected {(Find-Rejected 'File Cache Conflict') -ne [IntPtr]::Zero}
    Start-Sleep -Milliseconds 200
    [PushSmokeInput]::Keys((Find-Rejected 'File Cache Conflict'),[int[]]@(9,9,13))
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR_CONFLICT diff_ready revision=1 changes=3')}
    $comparison=Find-Rejected ('File Cache Conflict '+$taskMainPath)
    [IO.File]::WriteAllText($env:RUSTGIT_TEST_CLIPBOARD_FILE,'')
    $empty=Clipboard-Open $comparison $true 'Clipboard vs main.rs'
    Clipboard-Expect $empty '' $draft
    Clipboard-Close $empty $comparison
    [IO.File]::WriteAllText($env:RUSTGIT_TEST_CLIPBOARD_FILE,('x'*(2*1024*1024+1)))
    Clipboard-Choose (Clipboard-Menu $comparison $true) 2
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR_CLIPBOARD rejected reason=text_limit bytes=2097153')}
    if((Find-Rejected 'Clipboard vs main.rs') -ne [IntPtr]::Zero -or -not [PushSmokeInput]::IsWindowEnabled($comparison)){throw 'The oversized clipboard opened a comparison or disabled its owner.'}
    [IO.File]::WriteAllText($env:RUSTGIT_TEST_CLIPBOARD_FILE,$clipboardSource)
    $clip=Clipboard-Open $comparison $true 'Clipboard vs main.rs'
    Clipboard-Expect $clip $clipboardText $draft
    Capture-Rejected '01-clipboard-editor.png' $clip
    Clipboard-Focus $clip $false
    [PushSmokeInput]::Key($clip,65,$false,$true)
    [PushSmokeInput]::Type($clip,'Z')
    Clipboard-Expect $clip 'Z' $draft
    if([IO.File]::ReadAllText($env:RUSTGIT_TEST_CLIPBOARD_FILE) -ne $clipboardSource){throw 'Editing the scratch content changed its clipboard source.'}
    [PushSmokeInput]::Key($clip,90,$false,$true)
    Clipboard-Expect $clip $clipboardText $draft
    Clipboard-Focus $clip $true
    [PushSmokeInput]::Key($clip,35,$false,$true)
    [PushSmokeInput]::Type($clip,'Ω')
    Clipboard-Expect $clip $clipboardText ($draft+'Ω')
    [PushSmokeInput]::Key($clip,90,$false,$true)
    Clipboard-Expect $clip $clipboardText $draft
    [IO.File]::WriteAllText($env:RUSTGIT_TEST_CLIPBOARD_FILE,'nested 🦀')
    $nested=Clipboard-Open $clip $false 'Clipboard vs Editor'
    Clipboard-Expect $nested 'nested 🦀' $clipboardText
    [void][PushSmokeInput]::SendMessageW($clip,0x10,[IntPtr]::Zero,[IntPtr]::Zero)
    if(-not [PushSmokeInput]::IsWindow($clip) -or -not [PushSmokeInput]::IsWindow($nested)){throw 'Closing an owner destroyed its active clipboard child.'}
    Clipboard-Focus $nested $true
    [PushSmokeInput]::Key($nested,65,$false,$true)
    [PushSmokeInput]::Type($nested,'nested edit')
    Clipboard-Expect $nested 'nested 🦀' 'nested edit'
    Clipboard-Close $nested $clip
    Clipboard-Expect $clip 'nested edit' $draft
    Clipboard-Choose (Clipboard-Menu $clip $true) 5
    Clipboard-Choose (Clipboard-Menu $clip $true) 4
    if(-not (Read-RejectedLog).Contains('EDITOR_DIFF_MODE aligned=true sync=false')){throw 'The clipboard alignment mode lost its sync preference.'}
    Clipboard-Choose (Clipboard-Menu $clip $true) 4
    Clipboard-Close $clip $comparison
    [IO.File]::WriteAllText($env:RUSTGIT_TEST_CLIPBOARD_FILE,'incoming δ')
    $pane=Clipboard-Pane $comparison $true
    [PushSmokeInput]::Drag($comparison,$pane.x-23,$pane.y+22,$pane.x+170,$pane.y+22)
    $clip=Clipboard-Open $comparison $true 'Clipboard vs main.rs' 1
    Clipboard-Expect $clip 'incoming δ' 'memory α'
    $menu=Clipboard-Menu $clip $true
    $sync=[regex]::Matches((Read-RejectedLog),'EDITOR_DIFF_MENU row=5 label="Synchronize Scrolling" enabled=true checked=(true|false)')
    if(-not $sync.Count -or $sync[-1].Groups[1].Value -ne 'false'){throw 'The blank diff place did not retain its sync setting.'}
    [PushSmokeInput]::Key($menu,27)
    Wait-Rejected {-not [PushSmokeInput]::IsWindow($menu)}
    Capture-Rejected '02-selection.png' $clip
    Clipboard-Focus $clip $true
    [PushSmokeInput]::Key($clip,65,$false,$true)
    [PushSmokeInput]::Type($clip,'🚀')
    Clipboard-Expect $clip 'incoming δ' '🚀'
    [PushSmokeInput]::Key($clip,90,$false,$true)
    Clipboard-Expect $clip 'incoming δ' 'memory α'
    [PushSmokeInput]::Key($clip,89,$false,$true)
    Clipboard-Expect $clip 'incoming δ' '🚀'
    Clipboard-Focus $clip $false
    [PushSmokeInput]::Key($clip,65,$false,$true)
    [PushSmokeInput]::ControlAltKey($clip,82)
    Clipboard-Expect $clip 'incoming δ' 'incoming δ'
    Clipboard-Close $clip $comparison
    $expected=$draft.Replace('memory α','incoming δ')
    $clip=Clipboard-Open $comparison $false 'Clipboard vs Editor'
    Clipboard-Expect $clip 'incoming δ' $disk
    if(-not (Read-RejectedLog).Contains("EDITOR_CLIPBOARD opened hwnd=$($clip.ToInt64()) selected=false source_side=0 right_readonly=true")){throw 'The disk snapshot became editable in the clipboard window.'}
    Clipboard-Focus $clip $true
    [PushSmokeInput]::Type($clip,'BAD')
    [PushSmokeInput]::Key($clip,65,$false,$true)
    [PushSmokeInput]::ControlAltKey($clip,65)
    Clipboard-Expect $clip $disk $disk
    Capture-Rejected '03-readonly-source.png' $clip
    Clipboard-Close $clip $comparison
    # Reopen more text than the shared budget permits retaining at once.
    # Each closure must return its lease before the next comparison can open.
    $resourceText="resource 123456`n"*65536
    $resourceBytes=[Text.Encoding]::UTF8.GetByteCount($resourceText)
    [IO.File]::WriteAllText($env:RUSTGIT_TEST_CLIPBOARD_FILE,$resourceText)
    $memoryPhases=[Collections.Generic.List[object]]::new()
    # Use the same idle interval before and after the reopen sequence.
    Start-Sleep -Seconds 3
    $memoryPhases.Add((Clipboard-Memory 'before-reopen'))
    $taskProcess.Refresh();$reopenCpuStart=$taskProcess.TotalProcessorTime.TotalMilliseconds
    $reopenTimer=[Diagnostics.Stopwatch]::StartNew()
    foreach($iteration in 1..20){
        $clip=Clipboard-Open $comparison $false 'Clipboard vs Editor'
        Clipboard-Expect $clip $resourceText $disk
        if($iteration -eq 1){$memoryPhases.Add((Clipboard-Memory 'first-open'))}
        Clipboard-Close $clip $comparison
        if($iteration -in @(1,5,10,20)){$memoryPhases.Add((Clipboard-Memory ('closed-'+$iteration)))}
    }
    $reopenTimer.Stop()
    $taskProcess.Refresh();$reopenCpu=[math]::Round($taskProcess.TotalProcessorTime.TotalMilliseconds-$reopenCpuStart,2)
    $clipboardJobs=Clipboard-Count 'EDITOR_CLIPBOARD diff_ready '
    $taskProcess.Refresh();$idleStart=$taskProcess.TotalProcessorTime.TotalMilliseconds
    Start-Sleep -Seconds 3
    $taskProcess.Refresh();$idleCpu=[math]::Round($taskProcess.TotalProcessorTime.TotalMilliseconds-$idleStart,2)
    $memoryPhases.Add((Clipboard-Memory 'closed-idle'))
    if((Clipboard-Count 'EDITOR_CLIPBOARD diff_ready ') -ne $clipboardJobs){throw 'A closed clipboard comparison continued recalculating.'}
    if($idleCpu -gt 125){throw 'The closed clipboard comparison exceeded its idle CPU limit.'}
    # Two large, nearly identical documents must retain their distant change.
    # A row-capped full patch used to hide this change and disable transfers.
    $largeText="x`n"*500000
    $largeChanged=$largeText.Substring(0,$largeText.Length-2)+"y`n"
    [IO.File]::WriteAllText($env:RUSTGIT_TEST_CLIPBOARD_FILE,$largeText)
    $largeParent=Clipboard-Open $comparison $false 'Clipboard vs Editor'
    Clipboard-Expect $largeParent $largeText $disk
    [IO.File]::WriteAllText($env:RUSTGIT_TEST_CLIPBOARD_FILE,$largeChanged)
    $largeChild=Clipboard-Open $largeParent $false 'Clipboard vs Editor'
    Clipboard-Expect $largeChild $largeChanged $largeText
    Clipboard-Focus $largeChild $true
    [PushSmokeInput]::Key($largeChild,118)
    Wait-Rejected {(Clipboard-Pane $largeChild $true).first -ge 499985}
    Capture-Rejected '04-large-line-change.png' $largeChild
    Clipboard-Focus $largeChild $false
    [PushSmokeInput]::Key($largeChild,118)
    [PushSmokeInput]::ControlAltKey($largeChild,82)
    Clipboard-Expect $largeChild $largeChanged $largeChanged
    Clipboard-Close $largeChild $largeParent
    Clipboard-Expect $largeParent $largeChanged $disk
    Clipboard-Close $largeParent $comparison
    if([IO.File]::ReadAllText($taskMainPath) -ne $disk -or [IO.File]::GetLastWriteTimeUtc($taskMainPath) -ne $stamp){throw 'Clipboard editing wrote the disk file before Save.'}
    $revision=[regex]::Matches((Read-RejectedLog),'EDITOR_CONFLICT memory_changed revision=(\d+)')[-1].Groups[1].Value
    Wait-Rejected {(Read-RejectedLog).Contains("EDITOR_CONFLICT diff_ready revision=$revision ")}
    [PushSmokeInput]::Key($comparison,13,$false,$true)
    Wait-Rejected {-not [PushSmokeInput]::IsWindow($comparison) -and (Find-Rejected 'File Cache Conflict') -eq [IntPtr]::Zero}
    [PushSmokeInput]::Click($taskMain,550,118)
    [PushSmokeInput]::Key($taskMain,83,$false,$true)
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR saved id=1 dirty=false')}
    if([IO.File]::ReadAllText($taskMainPath) -ne $expected){throw 'Clipboard selection editing changed text outside the selected range.'}
    if([Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index'))) -ne $index -or (Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $head){throw 'Clipboard comparison changed the index or HEAD.'}
    [void][PushSmokeInput]::SendMessageW($taskMain,0x10,[IntPtr]::Zero,[IntPtr]::Zero)
    if(-not $taskProcess.WaitForExit(5000) -or $taskProcess.ExitCode -ne 0 -or -not $taskCopy.Wait(5000)){throw 'The clipboard test did not close normally.'}
    [ordered]@{result='passed';fixture=$taskRepo;executable=$taskExecutable;executable_sha256=$executableHash;native_tests=$true;gpui_test_support=$false;whole_document=$true;empty_clipboard=$true;normalized_crlf=$true;oversized_rejected=$true;selection=$true;shared_undo=$true;editable_scratch=$true;nested=$true;readonly_source=$true;both_transfer_directions=$true;separate_blank_modes=$true;owner_protected=$true;reopen_count=20;reopen_text_bytes=(20*$resourceBytes);reopen_cpu_ms=$reopenCpu;reopen_elapsed_ms=$reopenTimer.ElapsedMilliseconds;memory_phases=$memoryPhases;closed_idle_cpu_ms=$idleCpu;closed_idle_diff_events=0;large_line_count=500000;large_line_navigation=$true;large_line_transfer=$true;exact_saved_text=$true;system_clipboard_untouched=$true;index_head_preserved=$true}|ConvertTo-Json -Depth 4|Tee-Object -FilePath $taskResult
} catch {
    if($taskProcess -and -not $taskProcess.HasExited){
        $capture=0;foreach($title in @('Clipboard vs Editor','Clipboard vs main.rs',('File Cache Conflict '+$taskMainPath))){$window=Find-Rejected $title;if($window -ne [IntPtr]::Zero){Capture-Rejected ('failure-'+$capture+'.png') $window;$capture++}}
    }
    [ordered]@{result='failed';fixture=$taskRepo;error=$_.Exception.Message}|ConvertTo-Json|Set-Content -LiteralPath $taskResult
    throw
} finally {
    if($taskProcess -and -not $taskProcess.HasExited){
        foreach($title in @('Clipboard vs Editor','Clipboard vs main.rs',('File Cache Conflict '+$taskMainPath),'File Cache Conflict')){$window=Find-Rejected $title;if($window -ne [IntPtr]::Zero){[PushSmokeInput]::Key($window,27)}}
    }
    Stop-Rejected
}
