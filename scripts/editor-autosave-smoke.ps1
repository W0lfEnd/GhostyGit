$ErrorActionPreference='Stop'
if($env:RUSTGIT_ISOLATED_DESKTOP -ne '1'){
    & (Join-Path $PSScriptRoot 'native-desktop.ps1') -TestScript $PSCommandPath -OutputPath 'artifacts/editor-autosave-native-isolated.log'
    if($LASTEXITCODE -ne 0){throw 'The isolated autosave test failed. Read artifacts/editor-autosave-native-isolated.log.'}
    return
}
$taskRoot=Split-Path -Parent $PSScriptRoot
$taskRepo=Join-Path $taskRoot ('.references/editor-autosave-'+[guid]::NewGuid().ToString('N'))
$taskData=$taskRepo+'-app-data'
$taskArtifacts=Join-Path $taskRoot 'artifacts/editor-autosave-smoke'
[IO.Directory]::CreateDirectory($taskArtifacts)|Out-Null
$taskResult=Join-Path $taskArtifacts 'result.json'
[ordered]@{result='running';fixture=$taskRepo}|ConvertTo-Json|Set-Content -LiteralPath $taskResult
& python (Join-Path $PSScriptRoot 'create-fixture.py') $taskRepo
if($LASTEXITCODE -ne 0){throw 'Cannot create the autosave fixture.'}
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class SaveActivation {
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern IntPtr CreateWindowExW(uint ex,string kind,string title,uint style,int x,int y,int width,int height,IntPtr parent,IntPtr menu,IntPtr instance,IntPtr data);
 [DllImport("user32.dll")] public static extern bool DestroyWindow(IntPtr window);
 [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr window);
 [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
 [DllImport("user32.dll")] public static extern IntPtr SetActiveWindow(IntPtr window);
 [DllImport("user32.dll")] public static extern IntPtr GetActiveWindow();
 [DllImport("user32.dll")] public static extern IntPtr SetFocus(IntPtr window);
 [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr window,out uint pid);
 [DllImport("kernel32.dll")] static extern uint GetCurrentThreadId();
 [DllImport("user32.dll")] static extern bool AttachThreadInput(uint a,uint b,bool attach);
 public static void Activate(IntPtr main,IntPtr target) {
   uint pid;uint thread=GetWindowThreadProcessId(main,out pid),caller=GetCurrentThreadId();
   if(!AttachThreadInput(caller,thread,true))throw new Exception("Cannot attach activation queues.");
   try {SetForegroundWindow(target);SetActiveWindow(target);SetFocus(target);}
   finally {AttachThreadInput(caller,thread,false);}
 }
}
'@
$taskOracle=Get-Content -LiteralPath (Join-Path $taskRoot 'tests/data/save-lifecycle-oracle.json') -Raw|ConvertFrom-Json
$taskPaths=@((Join-Path $taskRepo 'src/main.rs'),(Join-Path $taskRepo 'README.md'))
function Save-Text([int]$Index){$text=Read-RejectedText $taskPaths[$Index];if($null -ne $text){$text.Replace("`r`n","`n")}}
function Save-Tab([int]$Id){
    $events=[regex]::Matches((Read-RejectedLog),"EDITOR_TAB id=$Id x=([\d.]+) y=([\d.]+) width=([\d.]+) height=([\d.]+)")
    if(-not $events.Count){throw "Missing autosave tab $Id."}
    $area=$events[-1]
    [PushSmokeInput]::Click($taskMain,([int][double]$area.Groups[1].Value+23),([int][double]$area.Groups[2].Value+10))
    Start-Sleep -Milliseconds 60
}
function Save-Replace([int]$Id,[string]$Text){
    Save-Tab $Id
    [PushSmokeInput]::Key($taskMain,65,$false,$true)
    $parts=$Text.Split("`n")
    for($i=0;$i -lt $parts.Length;$i++){
        if($i -gt 0){[PushSmokeInput]::Keys($taskMain,[int[]]@(13))}
        [PushSmokeInput]::Type($taskMain,$parts[$i])
    }
    Wait-Rejected {(Read-RejectedLog).Contains("EDITOR changed id=$Id dirty=true")}
}
function Save-Phase([string]$Phase){
    Wait-Rejected {(Save-Text 0) -ceq $taskOracle.($Phase+'-0').disk -and (Save-Text 1) -ceq $taskOracle.($Phase+'-1').disk}
    if((Read-RejectedLog).Contains('PANIC')){throw 'The autosave client reported a panic.'}
}
$taskOther=[IntPtr]::Zero
$taskMemory=@()
function Measure-SaveMemory([string]$Phase){
    $taskProcess.Refresh()
    $script:taskMemory+=[ordered]@{phase=$Phase;working_set_bytes=$taskProcess.WorkingSet64;private_bytes=$taskProcess.PrivateMemorySize64;peak_working_set_bytes=$taskProcess.PeakWorkingSet64}
}
try {
    [IO.File]::WriteAllText($taskPaths[0],"original`n")
    [IO.File]::WriteAllText($taskPaths[1],"original`r`n",[Text.UTF8Encoding]::new($true))
    $taskIndex=[Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index')))
    $taskHead=Test-RejectedGit $taskRepo @('rev-parse','HEAD')
    Start-Rejected 'editor-autosave'
    [SaveActivation]::Activate($taskMain,$taskMain)
    foreach($y in @(160,186)){
        [PushSmokeInput]::Click($taskMain,165,$y)
        Start-Sleep -Milliseconds 100
        [PushSmokeInput]::Keys($taskMain,[int[]]@(115))
        $id=if($y -eq 160){1}else{2}
        Wait-Rejected {(Read-RejectedLog).Contains("EDITOR_REFRESH unchanged id=$id")}
        Start-Sleep -Milliseconds 150
    }
    'AUTOSAVE stage=opened'
    Measure-SaveMemory 'opened'
    Save-Replace 1 $taskOracle.'edited-0'.memory
    Save-Replace 2 $taskOracle.'edited-1'.memory
    # Default inactivity saving is disabled in Rebased.
    Start-Sleep -Seconds 16
    if((Save-Text 0) -cne "original`n" -or (Save-Text 1) -cne "original`n"){throw 'Idle time saved a file with the default settings.'}
    Save-Tab 0
    [PushSmokeInput]::Key($taskMain,83,$false,$true)
    Save-Phase 'save-all'
    'AUTOSAVE stage=save-all'
    Measure-SaveMemory 'save-all'
    Capture-Rejected '01-save-all-from-log.png' $taskMain

    Save-Replace 1 $taskOracle.'deactivated-0'.memory
    Save-Replace 2 $taskOracle.'deactivated-1'.memory
    # An owned modal must not count as a switch to another application.
    [PushSmokeInput]::Key($taskMain,75,$true,$true)
    Wait-Rejected {(Find-Rejected ('Push Commits to '+[IO.Path]::GetFileName($taskRepo))) -ne [IntPtr]::Zero}
    $push=Find-Rejected ('Push Commits to '+[IO.Path]::GetFileName($taskRepo))
    [SaveActivation]::Activate($taskMain,$push)
    Start-Sleep -Milliseconds 500
    if((Save-Text 0) -cne $taskOracle.'save-all-0'.disk -or (Save-Text 1) -cne $taskOracle.'save-all-1'.disk){throw 'An owned modal triggered application autosave.'}
    [PushSmokeInput]::Keys($push,[int[]]@(27))
    Wait-Rejected {-not [PushSmokeInput]::IsWindow($push)}
    [SaveActivation]::Activate($taskMain,$taskMain)
    'AUTOSAVE stage=owned-modal'

    $before=[regex]::Matches((Read-RejectedLog),'EDITOR_SAVE_ALL automatic=true').Count
    $taskOther=[SaveActivation]::CreateWindowExW(0,'STATIC','Isolated autosave target',0x10CF0000,100,100,300,160,[IntPtr]::Zero,[IntPtr]::Zero,[IntPtr]::Zero,[IntPtr]::Zero)
    if($taskOther -eq [IntPtr]::Zero){throw 'Cannot create the isolated activation target.'}
    [SaveActivation]::Activate($taskMain,$taskOther)
    Wait-Rejected {[regex]::Matches((Read-RejectedLog),'EDITOR_SAVE_ALL automatic=true').Count -gt $before}
    Save-Phase 'deactivated'
    'AUTOSAVE stage=deactivated'
    [SaveActivation]::Activate($taskMain,$taskMain)
    [void][SaveActivation]::DestroyWindow($taskOther);$taskOther=[IntPtr]::Zero
    Capture-Rejected '02-application-autosave.png' $taskMain
    Measure-SaveMemory 'application-autosave'

    # A failed file must retain its draft and must not block the other file.
    Save-Replace 1 "retry first α😀`n"
    Save-Replace 2 "saved second β😀`n"
    [IO.File]::SetAttributes($taskPaths[0],[IO.FileAttributes]::ReadOnly)
    Save-Tab 0
    [PushSmokeInput]::Key($taskMain,83,$false,$true)
    Wait-Rejected {(Read-RejectedLog).Contains('The file is read-only.') -and (Save-Text 1) -ceq "saved second β😀`n"}
    if((Save-Text 0) -cne $taskOracle.'deactivated-0'.disk){throw 'A failed save changed the read-only file.'}
    Capture-Rejected '03-partial-save-error.png' $taskMain
    [IO.File]::SetAttributes($taskPaths[0],[IO.FileAttributes]::Normal)
    [PushSmokeInput]::Key($taskMain,83,$false,$true)
    Wait-Rejected {(Save-Text 0) -ceq "retry first α😀`n"}
    # A second Save All includes edits made after the first request.
    Save-Tab 1
    [PushSmokeInput]::Key($taskMain,35,$false,$true)
    [PushSmokeInput]::Type($taskMain,'early')
    [PushSmokeInput]::Key($taskMain,83,$false,$true)
    [PushSmokeInput]::Type($taskMain,'later')
    [PushSmokeInput]::Key($taskMain,83,$false,$true)
    Wait-Rejected {(Save-Text 0) -ceq "retry first α😀`nearlylater"}
    $bytes=[IO.File]::ReadAllBytes($taskPaths[1])
    if($bytes[0] -ne 239 -or $bytes[1] -ne 187 -or $bytes[2] -ne 191 -or [Text.Encoding]::UTF8.GetString($bytes) -notmatch "`r`n$"){throw 'Saving lost BOM or CRLF.'}
    if([Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index'))) -ne $taskIndex -or (Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $taskHead){throw 'Saving changed HEAD or the index.'}
    Start-Sleep -Seconds 2
    Measure-SaveMemory 'after-retry-idle'
    [void][PushSmokeInput]::SendMessageW($taskMain,0x10,[IntPtr]::Zero,[IntPtr]::Zero)
    if(-not $taskProcess.WaitForExit(5000) -or $taskProcess.ExitCode -ne 0){throw 'The autosave client did not close normally.'}
    [ordered]@{result='passed';fixture=$taskRepo;save_all_from_log=$true;application_deactivation=$true;owned_modal_excluded=$true;default_idle_disabled=$true;failed_file_retains_draft=$true;other_file_saved_after_failure=$true;concurrent_edits_preserved=$true;bom_crlf_preserved=$true;index_head_preserved=$true;main_process_memory=$taskMemory}|ConvertTo-Json -Depth 4|Tee-Object -FilePath $taskResult
} catch {
    if($taskProcess -and -not $taskProcess.HasExited){Capture-Rejected 'failure.png' $taskMain}
    [ordered]@{result='failed';fixture=$taskRepo;error=$_.Exception.Message}|ConvertTo-Json|Set-Content -LiteralPath $taskResult
    throw
} finally {
    if($taskOther -ne [IntPtr]::Zero){[void][SaveActivation]::DestroyWindow($taskOther)}
    if(Test-Path $taskPaths[0]){[IO.File]::SetAttributes($taskPaths[0],[IO.FileAttributes]::Normal)}
    Stop-Rejected
}
