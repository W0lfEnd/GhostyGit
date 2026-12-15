$ErrorActionPreference='Stop'
if($env:RUSTGIT_ISOLATED_DESKTOP -ne '1'){
    & (Join-Path $PSScriptRoot 'native-desktop.ps1') -TestScript $PSCommandPath -OutputPath 'artifacts/commit-context-native-isolated.log'
    if($LASTEXITCODE -ne 0){throw 'The isolated commit context test failed. Read artifacts/commit-context-native-isolated.log.'}
    return
}
$taskRoot=Split-Path -Parent $PSScriptRoot
$taskRepo=Join-Path $taskRoot ('.references/commit-context-'+[guid]::NewGuid().ToString('N'))
$taskData=$taskRepo+'-app-data'
$taskArtifacts=Join-Path $taskRoot 'artifacts/commit-context-smoke'
[IO.Directory]::CreateDirectory($taskArtifacts)|Out-Null
$taskResult=Join-Path $taskArtifacts 'result.json'
[ordered]@{result='running';fixture=$taskRepo}|ConvertTo-Json|Set-Content -LiteralPath $taskResult
& python (Join-Path $PSScriptRoot 'create-fixture.py') $taskRepo
if($LASTEXITCODE -ne 0){throw 'Cannot create the commit context fixture.'}
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')
$null=Test-RejectedGit $taskRepo @('reset','--hard','HEAD')
foreach($path in @('notes.txt','src/new_file.rs')){Remove-Item -LiteralPath (Join-Path $taskRepo $path)}
$taskOriginalHead=Test-RejectedGit $taskRepo @('rev-parse','HEAD')
$taskTarget=Test-RejectedGit $taskRepo @('rev-parse','HEAD^1')
$taskParent=Test-RejectedGit $taskRepo @('rev-parse','HEAD^1^1')
function Context-Open([int]$Row){
    $before=[regex]::Matches((Read-RejectedLog),'COMMIT_MENU opened ').Count
    [PushSmokeInput]::RightClick($taskMain,620,(135+$Row*26))
    Wait-Rejected {[regex]::Matches((Read-RejectedLog),'COMMIT_MENU opened ').Count -gt $before}
    Start-Sleep -Milliseconds 120
}
function Context-Item([int]$Index,[string]$Action){
    $separators=@(3,6,9,11,13|Where-Object {$_ -le $Index}).Count
    $actionEvent="COMMIT_MENU action=$Action "
    $before=[regex]::Matches((Read-RejectedLog),$actionEvent).Count
    for($attempt=0;$attempt -lt 3;$attempt++){
        $entry=[regex]::Matches((Read-RejectedLog),'COMMIT_MENU opened index=(\d+) id=[a-f0-9]+ x=([\d.]+) y=([\d.]+)')[-1]
        $x=[int][double]$entry.Groups[2].Value;$y=[int][double]$entry.Groups[3].Value
        [PushSmokeInput]::Click($taskMain,($x+65),($y+5+$Index*24+$separators*9+12))
        Wait-Rejected {
            $log=Read-RejectedLog
            [regex]::Matches($log,$actionEvent).Count -gt $before -or $log.LastIndexOf('STATE kind=Snapshot ') -gt $entry.Index
        }
        Start-Sleep -Milliseconds 150
        if([regex]::Matches((Read-RejectedLog),$actionEvent).Count -gt $before){return}
        Context-Open ([int]$entry.Groups[1].Value)
    }
    throw "The commit menu closed during each attempt to run $Action."
}
try {
    Start-Rejected 'commit-context' -FileLog
    # Right-click selects the hit row, including a row other than the left-click selection.
    [PushSmokeInput]::Click($taskMain,620,186)
    Context-Open 1
    $opened=[regex]::Matches((Read-RejectedLog),'COMMIT_MENU opened index=1 id=([a-f0-9]+)')[-1]
    if($opened.Groups[1].Value -ne $taskTarget){throw 'Right-click targeted a different commit.'}
    Capture-Rejected '01-commit-menu.png' $taskMain
    [PushSmokeInput]::Keys($taskMain,[int[]]@(27))
    Wait-Rejected {(Read-RejectedLog).Contains('COMMIT_MENU closed')}
    $before=[regex]::Matches((Read-RejectedLog),'COMMIT_MENU opened ').Count
    [PushSmokeInput]::Key($taskMain,121,$true)
    Wait-Rejected {[regex]::Matches((Read-RejectedLog),'COMMIT_MENU opened ').Count -gt $before}
    Context-Item 14 'Parent'
    Wait-Rejected {(Read-RejectedLog).Contains("COMMIT_SELECTED index=3 id=$taskParent")}
    # A click outside dismisses the menu without starting an operation.
    Context-Open 1
    $before=[regex]::Matches((Read-RejectedLog),'COMMIT_MENU closed').Count
    [PushSmokeInput]::Click($taskMain,1100,800)
    Wait-Rejected {[regex]::Matches((Read-RejectedLog),'COMMIT_MENU closed').Count -gt $before}
    if((Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $taskOriginalHead){throw 'Opening a context menu changed HEAD.'}

    $browsePath=Join-Path $taskRepo 'src/main.rs'
    $originalBytes=[IO.File]::ReadAllBytes($browsePath)
    $indexBefore=[Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index')))
    $localText='fn local_only() {}'+[char]10
    [IO.File]::WriteAllText($browsePath,$localText)
    Context-Open 1;Context-Item 4 'Browse'
    Wait-Rejected {(Read-RejectedLog).Contains("REVISION tree commit=$taskTarget path=")}
    Capture-Rejected '05-revision-root.png' $taskMain
    [PushSmokeInput]::Keys($taskMain,[int[]]@(40,13))
    Wait-Rejected {(Read-RejectedLog).Contains(('REVISION tree commit='+$taskTarget+' path="src"'))}
    [PushSmokeInput]::Keys($taskMain,[int[]]@(40,13))
    Wait-Rejected {(Read-RejectedLog).Contains("REVISION file id=1 commit=$taskTarget")}
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR_INPUT focused=true read_only=true')}
    Capture-Rejected '06-revision-file.png' $taskMain
    [PushSmokeInput]::Type($taskMain,'must not edit')
    [PushSmokeInput]::Key($taskMain,83,$false,$true)
    if([IO.File]::ReadAllText($browsePath) -ne $localText){throw 'Reading the historical file changed the worktree.'}
    [PushSmokeInput]::Click($taskMain,145,175)
    [PushSmokeInput]::Key($taskMain,68,$false,$true)
    Wait-Rejected {(Read-RejectedLog).Contains('STATE kind=CommitPreview')}
    Capture-Rejected '07-revision-file-compare-local.png' $taskMain
    [PushSmokeInput]::Key($taskMain,115,$false,$true)
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR active=1 order=[0, 1]')}
    [PushSmokeInput]::Key($taskMain,115,$false,$true)
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR closed id=1 order=[0]')}
    Context-Open 0;Context-Item 4 'Browse'
    Wait-Rejected {(Read-RejectedLog).Contains("REVISION active commit=$taskOriginalHead tabs=2")}
    Wait-Rejected {(Read-RejectedLog).Contains("REVISION tree commit=$taskOriginalHead path=")}
    Capture-Rejected '08-multiple-revision-tabs.png' $taskMain
    $beforeCount=[regex]::Matches((Read-RejectedLog),"REVISION active commit=$taskTarget tabs=1").Count
    [PushSmokeInput]::Click($taskMain,330,95)
    Wait-Rejected {[regex]::Matches((Read-RejectedLog),"REVISION active commit=$taskTarget tabs=1").Count -gt $beforeCount}
    [PushSmokeInput]::Click($taskMain,19,65)
    if((Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $taskOriginalHead -or
        [Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index'))) -ne $indexBefore) {
        throw 'Browsing a revision changed HEAD or the index.'
    }
    [IO.File]::WriteAllBytes($browsePath,$originalBytes)
    Start-Sleep -Milliseconds 400
    Context-Open 1;Context-Item 11 'Branch'
    [PushSmokeInput]::Type($taskMain,'from-context')
    [PushSmokeInput]::Keys($taskMain,[int[]]@(13))
    Wait-Rejected {(Test-RejectedGit $taskRepo @('branch','--show-current')) -eq 'from-context'}
    if((Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $taskTarget){throw 'New Branch used another commit.'}
    Wait-Rejected {(Read-RejectedLog).Contains('Created branch from-context.')}
    Start-Sleep -Milliseconds 500

    # All references remain in the log. The selected target remains the second row.
    Context-Open 1;Context-Item 12 'Tag'
    [PushSmokeInput]::Type($taskMain,'context-tag')
    [PushSmokeInput]::Keys($taskMain,[int[]]@(13))
    Wait-Rejected {(Read-RejectedLog).Contains('Created tag context-tag.')}
    if((Test-RejectedGit $taskRepo @('rev-parse','context-tag')) -ne $taskTarget){throw 'New Tag used another commit.'}
    Wait-Rejected {
        $log=Read-RejectedLog
        $log.LastIndexOf('STATE kind=Snapshot ') -gt $log.IndexOf('Created tag context-tag.')
    }
    [PushSmokeInput]::Click($taskMain,620,160)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::ControlAltKey($taskMain,78)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Type($taskMain,'shortcut-context')
    [PushSmokeInput]::Keys($taskMain,[int[]]@(13))
    Wait-Rejected {(Test-RejectedGit $taskRepo @('branch','--show-current')) -eq 'shortcut-context'}
    if((Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $taskTarget){throw 'Ctrl+Alt+N used HEAD instead of the selected commit.'}
    Start-Sleep -Milliseconds 500
    Context-Open 1;Context-Item 5 'Compare'
    Wait-Rejected {(Read-RejectedLog).Contains('COMPARISON source=')}
    Capture-Rejected '02-compare-with-local.png' $taskMain
    # Select Log. The comparison does not change the source revision.
    [PushSmokeInput]::Click($taskMain,390,64)
    Start-Sleep -Milliseconds 150
    Context-Open 3;Context-Item 6 'Reset'
    Wait-Rejected {(Read-RejectedLog).Contains("COMMIT_RESET opened id=$taskParent")}
    Capture-Rejected '03-reset-confirmation.png' $taskMain
    [PushSmokeInput]::Keys($taskMain,[int[]]@(27))
    if((Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $taskTarget){throw 'Escape performed a reset.'}
    $before=[regex]::Matches((Read-RejectedLog),'COMMIT_RESET opened ').Count
    Context-Open 3;Context-Item 6 'Reset'
    Wait-Rejected {[regex]::Matches((Read-RejectedLog),'COMMIT_RESET opened ').Count -gt $before}
    Capture-Rejected '04-reset-ready.png' $taskMain
    # Mixed is the default mode. Enter executes the explicit confirmation.
    [PushSmokeInput]::Keys($taskMain,[int[]]@(13))
    Wait-Rejected {(Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -eq $taskParent}
    Wait-Rejected {
        $log=Read-RejectedLog
        $action=$log.LastIndexOf('COMMIT_MENU action=Reset ')
        $reset=$log.LastIndexOf('Reset current branch to')
        $reset -gt $action -and $log.LastIndexOf('STATE kind=Snapshot ') -gt $reset
    }
    [void][PushSmokeInput]::SendMessageW($taskMain,0x10,[IntPtr]::Zero,[IntPtr]::Zero)
    if (-not $taskProcess.WaitForExit(5000) -or $taskProcess.ExitCode -ne 0) { throw 'The commit context test did not close normally.' }
    [ordered]@{result='passed';fixture=$taskRepo;mouse_context=$true;hit_commit_selection=$true;shift_f10=$true;escape=$true;outside_click=$true;parent_navigation=$true;revision_browser=$true;historical_file_readonly=$true;revision_file_diff=$true;revision_preserves_checkout=$true;new_branch=$true;new_branch_shortcut=$true;new_tag=$true;compare_with_local=$true;reset_confirmation=$true;reset_cancel_preserves_head=$true;reset_mixed=$true}|ConvertTo-Json|Tee-Object -FilePath $taskResult
} catch {
    if($taskProcess -and -not $taskProcess.HasExited){Capture-Rejected 'failure.png' $taskMain}
    [ordered]@{result='failed';fixture=$taskRepo;error=$_.Exception.Message}|ConvertTo-Json|Set-Content -LiteralPath $taskResult
    throw
} finally {Stop-Rejected}
