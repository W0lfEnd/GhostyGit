$ErrorActionPreference='Stop'
$taskRoot=Split-Path -Parent $PSScriptRoot
$taskFixture=Join-Path $taskRoot ('.references\shelf-'+[guid]::NewGuid().ToString('N'))
$taskArtifacts=Join-Path $taskRoot 'artifacts\shelf-smoke'
[IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
$taskResult=Join-Path $taskArtifacts 'result.json'
$taskMenu=(& python (Join-Path $PSScriptRoot 'create-menu-fixture.py') $taskFixture --all-refs) | ConvertFrom-Json
if($LASTEXITCODE -ne 0){throw 'Cannot create the isolated shelf fixture.'}
$taskRepo=$taskMenu.repo
$taskData=$taskMenu.data
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')
[IO.File]::WriteAllText((Join-Path $taskRepo 'README.md'),"unrelated staged`n")
$null=Test-RejectedGit $taskRepo @('add','README.md')
$taskUnrelated=Test-RejectedGit $taskRepo @('rev-parse',':README.md')
[IO.File]::WriteAllText((Join-Path $taskRepo 'README.md'),"unrelated working`n")
[IO.File]::WriteAllText((Join-Path $taskRepo 'untracked.txt'),"untracked`n")
$taskHead=Test-RejectedGit $taskRepo @('rev-parse','HEAD')
$taskLocal=[IO.File]::ReadAllText((Join-Path $taskRepo 'src/main.rs'))
function Shelf-Count([string]$State) {
    $refs=Test-RejectedGit $taskRepo @('for-each-ref','--format=%(refname)',"refs/rustgit/shelves/$State/")
    if(-not $refs){return 0}; return @($refs -split "`n").Count
}
function Shelf-Name { return (Test-RejectedGit $taskRepo @('for-each-ref','--format=%(contents:subject)','refs/rustgit/shelves/active/')) }
function Unrelated-Data {
    if((Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $taskHead -or (Test-RejectedGit $taskRepo @('rev-parse',':README.md')) -ne $taskUnrelated -or [IO.File]::ReadAllText((Join-Path $taskRepo 'README.md')) -ne "unrelated working`n" -or [IO.File]::ReadAllText((Join-Path $taskRepo 'untracked.txt')) -ne "untracked`n" -or (Test-RejectedGit $taskRepo @('stash','list'))){throw 'Shelf changed HEAD, unrelated local work, or the stash list.'}
}
function Open-Rename {
    [PushSmokeInput]::RightClick($taskMain,140,168)
    Start-Sleep -Milliseconds 180
    [PushSmokeInput]::Keys($taskMain,[int[]]@(40,40,40,13))
    Wait-Rejected {(Find-Rejected 'Rename Shelved Changelist') -ne [IntPtr]::Zero}
    $script:taskDialog=Find-Rejected 'Rename Shelved Changelist'
    if([PushSmokeInput]::IsWindowEnabled($taskMain)){throw 'The Shelf dialog did not disable its owner.'}
}
try {
    Start-Rejected 'shelf'
    [PushSmokeInput]::Click($taskMain,104,182)
    Start-Sleep -Milliseconds 200
    [PushSmokeInput]::Click($taskMain,140,640)
    Start-Sleep -Milliseconds 200
    [PushSmokeInput]::Type($taskMain,'Shelf Ї')
    Start-Sleep -Milliseconds 100
    Capture-Rejected '01-selected-changes.png' $taskMain
    [PushSmokeInput]::Click($taskMain,192,104)
    Wait-Rejected {(Shelf-Count 'active') -eq 1 -and (Read-RejectedLog) -match 'STASH selected=.*src/main.rs'}
    $taskInitialName=Shelf-Name
    Capture-Rejected '02-shelf-files.png' $taskMain
    if([IO.File]::ReadAllText((Join-Path $taskRepo 'src/main.rs')) -eq $taskLocal){throw 'Shelving did not roll back the selected file.'}
    Unrelated-Data
    [PushSmokeInput]::Click($taskMain,140,193)
    Wait-Rejected {(Read-RejectedLog) -match 'PREVIEW patch=.*local change'}
    Capture-Rejected '03-shelved-diff.png' $taskMain
    Open-Rename
    [PushSmokeInput]::Keys($taskDialog,[int[]]@(27))
    Wait-Rejected {(Find-Rejected 'Rename Shelved Changelist') -eq [IntPtr]::Zero}
    if((Shelf-Name) -ne $taskInitialName){throw 'Rename Cancel changed the shelf name.'}
    Open-Rename
    [PushSmokeInput]::Key($taskDialog,65,$false,$true)
    [PushSmokeInput]::Type($taskDialog,'Renamed shelf Ї')
    Capture-Rejected '04-rename.png' $taskDialog
    [PushSmokeInput]::Keys($taskDialog,[int[]]@(13))
    Wait-Rejected {(Shelf-Name) -eq 'Renamed shelf Ї' -and (Find-Rejected 'Rename Shelved Changelist') -eq [IntPtr]::Zero}
    Start-Sleep -Milliseconds 500
    [PushSmokeInput]::Keys($taskMain,[int[]]@(46))
    Wait-Rejected {(Find-Rejected 'Delete from Shelf') -ne [IntPtr]::Zero}
    $taskDialog=Find-Rejected 'Delete from Shelf'
    Capture-Rejected '05-delete-confirmation.png' $taskDialog
    [PushSmokeInput]::Keys($taskDialog,[int[]]@(27))
    Wait-Rejected {(Find-Rejected 'Delete from Shelf') -eq [IntPtr]::Zero}
    if((Shelf-Count 'active') -ne 1){throw 'Delete Cancel removed the shelf.'}
    [PushSmokeInput]::Keys($taskMain,[int[]]@(46))
    Wait-Rejected {(Find-Rejected 'Delete from Shelf') -ne [IntPtr]::Zero}
    [PushSmokeInput]::Keys((Find-Rejected 'Delete from Shelf'),[int[]]@(13))
    Wait-Rejected {(Shelf-Count 'deleted') -eq 1 -and (Shelf-Count 'active') -eq 0}
    Start-Sleep -Milliseconds 500
    [PushSmokeInput]::Click($taskMain,235,138)
    Start-Sleep -Milliseconds 500
    Capture-Rejected '06-recently-deleted.png' $taskMain
    [PushSmokeInput]::RightClick($taskMain,140,168)
    Start-Sleep -Milliseconds 180
    [PushSmokeInput]::Keys($taskMain,[int[]]@(35,13))
    Wait-Rejected {(Shelf-Count 'active') -eq 1 -and (Shelf-Count 'deleted') -eq 0}
    Start-Sleep -Milliseconds 500
    Capture-Rejected '07-restored-shelf.png' $taskMain
    [PushSmokeInput]::Click($taskMain,165,107)
    Wait-Rejected {(Shelf-Count 'applied') -eq 1 -and (Shelf-Count 'active') -eq 0}
    if([IO.File]::ReadAllText((Join-Path $taskRepo 'src/main.rs')) -ne $taskLocal){throw 'Pop did not restore the saved working content.'}
    Unrelated-Data
    Start-Sleep -Milliseconds 500
    [PushSmokeInput]::Click($taskMain,110,138)
    Start-Sleep -Milliseconds 500
    Capture-Rejected '08-already-unshelved.png' $taskMain
    Stop-Rejected
    Start-Rejected 'shelf-reopened'
    [PushSmokeInput]::Click($taskMain,146,64)
    Wait-Rejected {(Read-RejectedLog) -match 'STASH list=0'}
    [PushSmokeInput]::Click($taskMain,110,138)
    Wait-Rejected {(Read-RejectedLog) -match 'STASH list=1'}
    Capture-Rejected '09-shelf-after-restart.png' $taskMain
    Unrelated-Data
    Start-Sleep -Milliseconds 800
    $idle=Read-RejectedLog
    Start-Sleep -Milliseconds 1400
    if((Read-RejectedLog) -ne $idle){throw 'The idle Shelf view continued to refresh.'}
    $taskProcess.Refresh()
    if($taskInitialName -ne 'Shelf Ї'){throw 'The message field did not supply the shelf name.'}
    [ordered]@{result='passed';fixture=$taskFixture;selected_shelve=$true;diff_preview=$true;rename_and_cancel=$true;delete_cancel_and_restore=$true;pop=$true;already_unshelved=$true;restart=$true;unrelated_work_kept=$true;stash_list_kept=$true;idle_refresh_loop=$false;working_set_mib=[math]::Round($taskProcess.WorkingSet64/1MB,2);private_memory_mib=[math]::Round($taskProcess.PrivateMemorySize64/1MB,2)} | ConvertTo-Json | Tee-Object -FilePath $taskResult
} catch {
    [ordered]@{result='failed';fixture=$taskFixture;error=$_.Exception.Message} | ConvertTo-Json | Set-Content -LiteralPath $taskResult
    throw
} finally { Stop-Rejected }
