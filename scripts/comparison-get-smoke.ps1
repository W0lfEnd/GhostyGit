$ErrorActionPreference='Stop'
$taskRoot=Split-Path -Parent $PSScriptRoot
$taskFixture=Join-Path $taskRoot ('.references\comparison-get-' + [guid]::NewGuid().ToString('N'))
$taskArtifacts=Join-Path $taskRoot 'artifacts\comparison-get-smoke'
[IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
$taskResult=Join-Path $taskArtifacts 'result.json'
if(Test-Path -LiteralPath $taskResult){Remove-Item -LiteralPath $taskResult}
$taskMenu=(& python (Join-Path $PSScriptRoot 'create-menu-fixture.py') $taskFixture --all-refs) | ConvertFrom-Json
if($LASTEXITCODE -ne 0){throw 'Cannot create the Get from Branch fixture.'}
$taskRepo=$taskMenu.repo
$taskData=$taskMenu.data
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')
$null=Test-RejectedGit $taskRepo @('restore','--worktree','--','src/main.rs')
[IO.Directory]::CreateDirectory((Join-Path $taskRepo 'group')) | Out-Null
foreach($name in @('a','b','old')){[IO.File]::WriteAllText((Join-Path $taskRepo "group/$name.txt"),("base $name`n"*12))}
[IO.File]::WriteAllText((Join-Path $taskRepo 'remove.txt'),"base removal`n")
[IO.File]::WriteAllText((Join-Path $taskRepo 'z.txt'),"base z`n")
$null=Test-RejectedGit $taskRepo @('add','--','group','remove.txt','z.txt')
$null=Test-RejectedGit $taskRepo @('commit','-m','Get base')
$null=Test-RejectedGit $taskRepo @('switch','-c','get-feature')
[IO.Directory]::CreateDirectory((Join-Path $taskRepo 'other')) | Out-Null
$null=Test-RejectedGit $taskRepo @('mv','group/old.txt','other/new.txt')
$null=Test-RejectedGit $taskRepo @('rm','remove.txt')
foreach($name in @('a','b')){[IO.File]::WriteAllText((Join-Path $taskRepo "group/$name.txt"),("reference $name`n"*12))}
[IO.File]::WriteAllText((Join-Path $taskRepo 'added.txt'),"reference addition`n")
[IO.File]::WriteAllText((Join-Path $taskRepo 'z.txt'),"reference z`n")
$null=Test-RejectedGit $taskRepo @('add','--','group','added.txt','z.txt')
$null=Test-RejectedGit $taskRepo @('commit','-m','Get source')
$null=Test-RejectedGit $taskRepo @('switch','main')
[IO.File]::WriteAllText((Join-Path $taskRepo 'group/a.txt'),"staged a`n")
[IO.File]::WriteAllText((Join-Path $taskRepo 'README.md'),"unrelated staged`n")
$null=Test-RejectedGit $taskRepo @('add','--','group/a.txt','README.md')
[IO.File]::WriteAllText((Join-Path $taskRepo 'group/a.txt'),"working a`n")
[IO.File]::WriteAllText((Join-Path $taskRepo 'group/b.txt'),"working b`n")
[IO.File]::WriteAllText((Join-Path $taskRepo 'README.md'),"unrelated working`n")
[IO.File]::WriteAllText((Join-Path $taskRepo 'untracked.txt'),"untracked`n")
$taskHead=Test-RejectedGit $taskRepo @('rev-parse','HEAD')
$taskUnrelated=Test-RejectedGit $taskRepo @('rev-parse',':README.md')
$taskIndex=[Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index')))
function Event-Count([string]$Pattern){return [regex]::Matches((Read-RejectedLog),$Pattern).Count}
function Dialog-Handle {return Find-Rejected "Get from Branch 'get-feature'"}
function Error-Handle {return Find-Rejected 'Cannot Copy Changes'}
function Wait-Dialog([int]$Modified,[int]$Before) {
    Wait-Rejected {(Dialog-Handle) -ne [IntPtr]::Zero -and (Event-Count "COMPARISON_GET prepared modified=$Modified") -gt $Before}
    $handle=Dialog-Handle
    if([PushSmokeInput]::IsWindowEnabled($taskMain) -or [PushSmokeInput]::GetWindow($handle,4) -ne $taskMain){throw 'The Get confirmation has the wrong modal owner.'}
}
function Click-Row([int]$Row,[bool]$Shift=$false) {
    [PushSmokeInput]::ClickModified($taskMain,150,(220+$Row*24),$Shift,$false)
    Start-Sleep -Milliseconds 200
}
function Open-Get([int]$Modified) {
    $before=Event-Count "COMPARISON_GET prepared modified=$Modified"
    [PushSmokeInput]::Click($taskMain,103,191)
    Wait-Dialog $Modified $before
}
function Wait-Closed {
    Wait-Rejected {(Dialog-Handle) -eq [IntPtr]::Zero -and (Error-Handle) -eq [IntPtr]::Zero -and [PushSmokeInput]::IsWindowEnabled($taskMain)}
    Start-Sleep -Milliseconds 200
}
function Clean-Get([int]$Remaining) {
    $before=Event-Count 'COMPARISON_GET finished error=None'
    [PushSmokeInput]::Click($taskMain,103,191)
    Wait-Rejected {(Event-Count 'COMPARISON_GET finished error=None') -gt $before -and (Dialog-Handle) -eq [IntPtr]::Zero}
    Wait-Closed
    $reload=([regex]::Matches((Read-RejectedLog),'COMPARISON_GET reloaded files=(\d+)') | Select-Object -Last 1)
    if([int]$reload.Groups[1].Value -ne $Remaining){throw "The comparison did not reload $Remaining remaining files."}
}
function Unrelated-Data {
    if((Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $taskHead -or (Test-RejectedGit $taskRepo @('rev-parse',':README.md')) -ne $taskUnrelated -or [IO.File]::ReadAllText((Join-Path $taskRepo 'README.md')) -ne "unrelated working`n" -or [IO.File]::ReadAllText((Join-Path $taskRepo 'untracked.txt')) -ne "untracked`n"){throw 'Get changed HEAD or unrelated local work.'}
}
try {
    Start-Rejected 'comparison-get'
    [PushSmokeInput]::Click($taskMain,355,20)
    Start-Sleep -Milliseconds 200
    [PushSmokeInput]::Key($taskMain,65,$false,$true)
    [PushSmokeInput]::Type($taskMain,'get-feature')
    Start-Sleep -Milliseconds 200
    [PushSmokeInput]::DirectKeys($taskMain,[int[]]@(36,13))
    Start-Sleep -Milliseconds 200
    [PushSmokeInput]::DirectKeys($taskMain,[int[]]@(36,40,40,40,13))
    Wait-Rejected {(Read-RejectedLog).Contains('COMPARISON_DIFF swapped=false path=Some("group/a.txt") error=false')}
    $snapshots=Event-Count 'STATE kind=Snapshot'
    Capture-Rejected '01-get-toolbar.png' $taskMain
    [PushSmokeInput]::Key($taskMain,32,$false,$true)
    Start-Sleep -Milliseconds 200
    $before=Event-Count 'COMPARISON_GET prepared'
    [PushSmokeInput]::Click($taskMain,103,191)
    Start-Sleep -Milliseconds 500
    if((Event-Count 'COMPARISON_GET prepared') -ne $before -or (Dialog-Handle) -ne [IntPtr]::Zero){throw 'Get accepted an empty selection.'}
    Click-Row 1
    Open-Get 1
    Capture-Rejected '02-single-overwrite-confirmation.png' (Dialog-Handle)
    [PushSmokeInput]::Keys((Dialog-Handle),[int[]]@(27))
    Wait-Closed
    if([Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index'))) -ne $taskIndex -or [IO.File]::ReadAllText((Join-Path $taskRepo 'group/a.txt')) -ne "working a`n"){throw 'Cancel changed selected files or the index.'}
    Open-Get 1
    [IO.File]::WriteAllText((Join-Path $taskRepo 'group/a.txt'),"working after prompt`n")
    [PushSmokeInput]::Keys((Dialog-Handle),[int[]]@(13))
    Wait-Rejected {(Error-Handle) -ne [IntPtr]::Zero -and (Read-RejectedLog).Contains('The selected files changed.')}
    Capture-Rejected '03-stale-confirmation-refused.png' (Error-Handle)
    if([IO.File]::ReadAllText((Join-Path $taskRepo 'group/a.txt')) -ne "working after prompt`n" -or (Test-RejectedGit $taskRepo @('show',':group/a.txt')) -ne 'staged a'){throw 'The stale confirmation replaced new local work.'}
    [PushSmokeInput]::Keys((Error-Handle),[int[]]@(13))
    Wait-Closed
    Click-Row 1
    Click-Row 2 $true
    Open-Get 2
    Capture-Rejected '04-multiple-overwrite-confirmation.png' (Dialog-Handle)
    [PushSmokeInput]::Keys((Dialog-Handle),[int[]]@(9,13))
    Wait-Closed
    if([IO.File]::ReadAllText((Join-Path $taskRepo 'group/b.txt')) -ne "working b`n"){throw 'Keyboard Cancel changed the second file.'}
    $before=Event-Count 'COMPARISON_GET prepared modified=2'
    [PushSmokeInput]::RightClick($taskMain,150,244)
    Capture-Rejected '05-context-menu-keeps-multiple-selection.png' $taskMain
    [PushSmokeInput]::Keys($taskMain,[int[]]@(40,13))
    Wait-Dialog 2 $before
    $beforeFinished=Event-Count 'COMPARISON_GET finished error=None'
    [PushSmokeInput]::Keys((Dialog-Handle),[int[]]@(13))
    Wait-Rejected {(Event-Count 'COMPARISON_GET finished error=None') -gt $beforeFinished}
    Wait-Closed
    foreach($path in @('group/a.txt','group/b.txt')){if((Test-RejectedGit $taskRepo @('rev-parse',":$path")) -ne (Test-RejectedGit $taskRepo @('rev-parse',"get-feature:$path"))){throw "Get did not stage the source version: $path"}}
    Capture-Rejected '06-copied-files-removed-from-comparison.png' $taskMain
    Unrelated-Data
    [PushSmokeInput]::Click($taskMain,120,155)
    Wait-Rejected {(Read-RejectedLog).Contains('COMPARISON_DIFF swapped=true path=Some("group/old.txt") error=false')}
    Clean-Get 4
    if((Test-Path -LiteralPath (Join-Path $taskRepo 'group/old.txt')) -or -not (Test-Path -LiteralPath (Join-Path $taskRepo 'other/new.txt'))){throw 'Get did not apply the source rename after Swap.'}
    Capture-Rejected '07-swapped-rename-copied.png' $taskMain
    Clean-Get 3
    if([IO.File]::ReadAllText((Join-Path $taskRepo 'added.txt')) -ne "reference addition`n"){throw 'Get did not add the source file.'}
    [IO.File]::WriteAllText((Join-Path $taskRepo 'remove.txt'),"dirty deletion`n")
    Start-Sleep -Milliseconds 500
    Click-Row 1
    Open-Get 1
    [PushSmokeInput]::Keys((Dialog-Handle),[int[]]@(13))
    Wait-Rejected {(Error-Handle) -ne [IntPtr]::Zero}
    Capture-Rejected '08-git-refuses-dirty-deletion.png' (Error-Handle)
    if([IO.File]::ReadAllText((Join-Path $taskRepo 'remove.txt')) -ne "dirty deletion`n"){throw 'The failed Git deletion lost local content.'}
    [PushSmokeInput]::Keys((Error-Handle),[int[]]@(13))
    Wait-Closed
    $selection=([regex]::Matches((Read-RejectedLog),'COMPARISON_SELECTION[^\r\n]+') | Select-Object -Last 1).Value
    if($selection -notmatch 'files=1' -or $selection -notmatch 'preview=Some\(1\)'){throw 'The failed Get lost the selected deletion.'}
    $null=Test-RejectedGit $taskRepo @('restore','--worktree','--','remove.txt')
    Start-Sleep -Milliseconds 500
    Clean-Get 2
    Click-Row 1
    Clean-Get 1
    Capture-Rejected '09-all-selected-changes-copied.png' $taskMain
    if(Test-Path -LiteralPath (Join-Path $taskRepo 'remove.txt')){throw 'The clean deletion did not remove its file.'}
    if([IO.File]::ReadAllText((Join-Path $taskRepo 'z.txt')) -ne "reference z`n"){throw 'The final Get did not copy its source.'}
    $historyRefreshes=(Event-Count 'STATE kind=Snapshot')-$snapshots
    Unrelated-Data
    Start-Sleep -Milliseconds 700
    $idle=Read-RejectedLog
    Start-Sleep -Milliseconds 1600
    if((Read-RejectedLog) -ne $idle){throw 'The idle Get view continued to refresh.'}
    $taskProcess.Refresh()
    [ordered]@{result='passed';fixture=$taskFixture;empty_selection_disabled=$true;single_and_multiple_confirmation=$true;cancel_keeps_data=$true;stale_confirmation_refused=$true;context_menu_multiple_get=$true;source_content_staged=$true;swapped_rename=$true;addition_and_deletion=$true;git_error_and_retry=$true;failed_selection_kept=$true;comparison_reloaded=$true;head_and_unrelated_work_kept=$true;history_refreshes_from_watcher=$historyRefreshes;idle_refresh_loop=$false;working_set_mib=[math]::Round($taskProcess.WorkingSet64/1MB,2);private_memory_mib=[math]::Round($taskProcess.PrivateMemorySize64/1MB,2)} | ConvertTo-Json | Tee-Object -FilePath $taskResult
} catch {
    [ordered]@{result='failed';fixture=$taskFixture;error=$_.Exception.Message} | ConvertTo-Json | Set-Content -LiteralPath $taskResult
    throw
} finally { Stop-Rejected }
