$ErrorActionPreference='Stop'
if($env:RUSTGIT_ISOLATED_DESKTOP -ne '1'){
    & (Join-Path $PSScriptRoot 'native-desktop.ps1') -TestScript $PSCommandPath -OutputPath 'artifacts/tree-tabs-native.log'
    if($LASTEXITCODE -ne 0){throw 'The native tree and tab test failed.'}
    return
}
$taskRoot=Split-Path -Parent $PSScriptRoot
$taskRepo=Join-Path $taskRoot ('.references/tree-tabs-'+[guid]::NewGuid().ToString('N'))
$taskData=$taskRepo+'-app-data'
$taskArtifacts=Join-Path $taskRoot 'artifacts/tree-tabs-smoke'
[IO.Directory]::CreateDirectory($taskArtifacts)|Out-Null
$taskResult=Join-Path $taskArtifacts 'result.json'
& python (Join-Path $PSScriptRoot 'create-fixture.py') $taskRepo
if($LASTEXITCODE -ne 0){throw 'Cannot create the native fixture.'}
1..12|ForEach-Object {[IO.File]::WriteAllText((Join-Path $taskRepo ("src/long_fixture_filename_{0:D2}.rs" -f $_)),"pub fn fixture() {}`n")}
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')
function Row-Project([string]$Path){
    $matches=[regex]::Matches((Read-RejectedLog),'PROJECT_ROW index=(\d+) path="([^"]*)" directory=(true|false) expanded=(true|false) x=([\d.-]+) y=([\d.-]+) width=([\d.]+) height=([\d.]+)')
    for($i=$matches.Count-1;$i -ge 0;$i--){
        $match=$matches[$i]
        $name=('"'+$match.Groups[2].Value+'"'|ConvertFrom-Json).Replace('\','/')
        if($name -eq $Path){return $match}
    }
    return $null
}
function Click-Project([string]$Path,[switch]$Chevron,[switch]$Double){
    $match=Row-Project $Path
    if(-not $match){throw "No visible Project row for $Path."}
    $depth=if($Path){$Path.Split('/').Count}else{0}
    $x=[int]([double]$match.Groups[5].Value+12+20*$depth+$(if($Chevron){8}else{55}))
    $y=[int]([double]$match.Groups[6].Value+12)
    [PushSmokeInput]::Click($taskMain,$x,$y)
    if($Double){Start-Sleep -Milliseconds 65;[PushSmokeInput]::Click($taskMain,$x,$y)}
    Start-Sleep -Milliseconds 180
}
function Key-Tree([int]$Key){[PushSmokeInput]::Keys($taskMain,[int[]]@($Key));Start-Sleep -Milliseconds 130}
function Tab-Bounds([string]$Id){
    $matches=[regex]::Matches((Read-RejectedLog),"EDITOR_TAB id=$Id x=([\d.-]+) y=([\d.-]+) width=([\d.]+) height=([\d.]+)")
    if(-not $matches.Count){throw "No tab bounds for $Id."}
    return [int[]]@(1..4|ForEach-Object {[math]::Round([double]$matches[-1].Groups[$_].Value)})
}
function Menu-Tab([string]$Id){
    $b=Tab-Bounds $Id
    [PushSmokeInput]::RightClick($taskMain,($b[0]+30),($b[1]+12))
    Start-Sleep -Milliseconds 150
}
function Group-TabBounds([int]$Group,[int]$Id){
    $matches=[regex]::Matches((Read-RejectedLog),"EDITOR_GROUP_TAB group=$Group id=$Id x=([\d.-]+) y=([\d.-]+) width=([\d.]+) height=([\d.]+)")
    if(-not $matches.Count){throw "No bounds for tab $Id in group $Group."}
    return [int[]]@(1..4|ForEach-Object {[math]::Round([double]$matches[-1].Groups[$_].Value)})
}
function Menu-FromEnd([int]$Up){
    Key-Tree 35
    for($step=0;$step -le $Up;$step++){Key-Tree 38}
    Key-Tree 13
}
function Menu-GroupTab([int]$Group,[int]$Id){
    $tab=Group-TabBounds $Group $Id
    [PushSmokeInput]::RightClick($taskMain,($tab[0]+30),($tab[1]+12))
    Start-Sleep -Milliseconds 150
}
function Drag-ToWindow([IntPtr]$Source,[int[]]$From,[IntPtr]$Destination,[int[]]$To){
    $sourceOrigin=[PushSmokeInput+Point]::new()
    $target=[PushSmokeInput+Point]::new()
    $target.X=$To[0]+30
    $target.Y=$To[1]+12
    if(-not [PushSmokeInput]::ClientToScreen($Source,[ref]$sourceOrigin) -or -not [PushSmokeInput]::ClientToScreen($Destination,[ref]$target)){
        throw 'Cannot map the source and destination client coordinates.'
    }
    [PushSmokeInput]::Drag($Source,($From[0]+30),($From[1]+12),($target.X-$sourceOrigin.X),($target.Y-$sourceOrigin.Y))
}
try {
    Start-Rejected 'tree-tabs'
    [PushSmokeInput]::Click($taskMain,19,103)
    Wait-Rejected {(Read-RejectedLog).Contains('PROJECT directory=""')}
    Wait-Rejected {(Row-Project 'src') -ne $null}
    Click-Project 'src' -Chevron
    Wait-Rejected {(Row-Project 'src/long_fixture_filename_01.rs') -ne $null}
    $count=[regex]::Matches((Read-RejectedLog),'EDITOR active=').Count
    Click-Project 'src/long_fixture_filename_01.rs'
    Key-Tree 40
    Key-Tree 38
    if([regex]::Matches((Read-RejectedLog),'EDITOR active=').Count -ne $count){throw 'Selecting a Project file opened an editor.'}
    Key-Tree 37
    Key-Tree 37
    Wait-Rejected {(Row-Project 'src').Groups[4].Value -eq 'false'}
    Key-Tree 39
    Wait-Rejected {(Row-Project 'src').Groups[4].Value -eq 'true'}
    Click-Project 'src/long_fixture_filename_01.rs' -Double
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR active=1 ')}
    [PushSmokeInput]::Key($taskMain,35,$false,$true)
    [PushSmokeInput]::Type($taskMain,'// edit after double-click')
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR changed id=1 dirty=true')}
    [PushSmokeInput]::Key($taskMain,90,$false,$true)
    for($id=2;$id -le 7;$id++){
        Click-Project ("src/long_fixture_filename_{0:D2}.rs" -f ($id-1))
        Key-Tree 40
        Key-Tree 13
        Wait-Rejected {(Read-RejectedLog).Contains("EDITOR active=$id ")}
    }
    Wait-Rejected { if((Read-RejectedLog).Contains('EDITOR_TAB id=7 ')){ $visible=Tab-Bounds 7; return ($visible[0]+$visible[2] -le 1540) }; return $false }
    [PushSmokeInput]::Wheel($taskMain,600,53,1440)
    Start-Sleep -Milliseconds 250
    $before=Tab-Bounds 1
    [PushSmokeInput]::Wheel($taskMain,600,53,-480)
    Start-Sleep -Milliseconds 250
    $after=Tab-Bounds 1
    if($after[0] -ge $before[0]){throw 'The vertical mouse wheel did not move the tab strip.'}
    [PushSmokeInput]::Wheel($taskMain,600,53,480)
    Start-Sleep -Milliseconds 250
    $first=Tab-Bounds 1
    $dragX=$first[0]+30
    $dragY=$first[1]+12
    [void][PushSmokeInput]::SendMessageW($taskMain,0x201,[IntPtr]1,[IntPtr]($dragX+($dragY -shl 16)))
    [void][PushSmokeInput]::SendMessageW($taskMain,0x200,[IntPtr]1,[IntPtr](900+($dragY -shl 16)))
    Start-Sleep -Milliseconds 200
    $beforeDragWheel=(Tab-Bounds 3)[0]
    [PushSmokeInput]::Wheel($taskMain,900,$dragY,-480)
    Wait-Rejected {(Tab-Bounds 3)[0] -lt $beforeDragWheel}
    [void][PushSmokeInput]::SendMessageW($taskMain,0x202,[IntPtr]::Zero,[IntPtr](200+(168 -shl 16)))
    [PushSmokeInput]::Wheel($taskMain,600,53,1440)
    Start-Sleep -Milliseconds 250
    Menu-Tab 1
    Capture-Rejected '01-tab-menu.png' $taskMain
    Menu-FromEnd 1
    Wait-Rejected {(Read-RejectedLog).Contains('TAB_MENU action=Pin target=Editor(1)')}
    Menu-Tab 2
    Key-Tree 40
    Key-Tree 13
    Wait-Rejected {(Read-RejectedLog).Contains('TAB_MENU action=Others target=Editor(2)') -and (Read-RejectedLog).Contains('order=[0, 1, 2]')}
    Menu-Tab 2
    Key-Tree 36
    Key-Tree 40
    Key-Tree 40
    Key-Tree 40
    Key-Tree 13
    Wait-Rejected {(Read-RejectedLog).Contains('TAB_MENU action=Unpinned target=Editor(2)') -and (Read-RejectedLog).Contains('order=[0, 1]')}
    [PushSmokeInput]::Key($taskMain,84,$true,$true)
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR reopened id=2')}
    Menu-Tab 2
    Menu-FromEnd 8
    Wait-Rejected {(Find-Rejected 'Copy') -ne [IntPtr]::Zero}
    [PushSmokeInput]::Keys((Find-Rejected 'Copy'),[int[]]@(13))
    Wait-Rejected {(Find-Rejected 'Copy') -eq [IntPtr]::Zero -and (Read-RejectedLog).Contains('COPY_PATH format=Absolute files=1 ')}
    Menu-Tab 1
    Key-Tree 13
    Wait-Rejected {(Read-RejectedLog).Contains('TAB_MENU action=Close target=Editor(1)') -and (Read-RejectedLog).Contains('order=[0, 2]')}
    # Enable directory grouping through the actual toolbar popup.
    [PushSmokeInput]::Click($taskMain,19,103)
    Start-Sleep -Milliseconds 200
    [PushSmokeInput]::Click($taskMain,297,107)
    Capture-Rejected '02-grouping-menu.png' $taskMain
    Key-Tree 35
    Key-Tree 13
    Wait-Rejected {(Test-Path -LiteralPath (Join-Path $taskData 'changes-grouping.json')) -and [IO.File]::ReadAllText((Join-Path $taskData 'changes-grouping.json')).Trim() -eq 'true'}
    Capture-Rejected '03-grouped-changes.png' $taskMain
    [PushSmokeInput]::Click($taskMain,170,181)
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR active=18446744073709551614 ')}
    Key-Tree 37
    Key-Tree 37
    Key-Tree 39
    Key-Tree 39
    Key-Tree 40
    Wait-Rejected {(Read-RejectedLog) -match 'UI_CHANGE cursor=Some\(File\("README.md"\)\)'}
    Capture-Rejected '04-grouped-arrow-preview.png' $taskMain
    # The second pane shares edits and history with the first pane.
    Menu-Tab 2
    Menu-FromEnd 6
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR_SPLIT group=1 source=0 id=2 down=false moved=false')}
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR_GROUP_TAB group=1 id=2 ')}
    Capture-Rejected '05-editor-split-right.png' $taskMain
    $beforeResize=Group-TabBounds 1 2
    Menu-GroupTab 1 2
    Menu-FromEnd 5
    Wait-Rejected {(Group-TabBounds 1 2)[1] -gt ($beforeResize[1]+100)}
    Menu-GroupTab 1 2
    Menu-FromEnd 5
    Wait-Rejected {(Group-TabBounds 1 2)[1] -eq $beforeResize[1]}
    $divider=$beforeResize[0]-10
    [PushSmokeInput]::Drag($taskMain,$divider,220,($divider+100),220)
    Wait-Rejected {(Group-TabBounds 1 2)[0] -gt ($beforeResize[0]+70)}
    $file=Join-Path $taskRepo 'src/long_fixture_filename_02.rs'
    $initial=[IO.File]::ReadAllText($file)
    [PushSmokeInput]::Key($taskMain,35,$false,$true)
    [PushSmokeInput]::Type($taskMain,'// split edit')
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR changed id=2 dirty=true')}
    $primary=Tab-Bounds 2
    [PushSmokeInput]::Click($taskMain,($primary[0]+30),($primary[1]+12))
    Start-Sleep -Milliseconds 200
    [PushSmokeInput]::Key($taskMain,83,$false,$true)
    Wait-Rejected {[IO.File]::ReadAllText($file) -eq ($initial+'// split edit')}
    # The first undo restores the edit's caret in the other view.
    [PushSmokeInput]::Key($taskMain,90,$false,$true)
    Start-Sleep -Milliseconds 130
    [PushSmokeInput]::Key($taskMain,90,$false,$true)
    Start-Sleep -Milliseconds 130
    [PushSmokeInput]::Key($taskMain,83,$false,$true)
    Wait-Rejected {[IO.File]::ReadAllText($file) -eq $initial}
    # Move the main tab into the other group and collapse both groups again.
    $primary=Tab-Bounds 2
    $secondary=Group-TabBounds 1 2
    $baseline=(Read-RejectedLog).Length
    [PushSmokeInput]::Drag($taskMain,($primary[0]+30),($primary[1]+12),($secondary[0]+30),($secondary[1]+12))
    Wait-Rejected {(Read-RejectedLog).IndexOf('EDITOR closed id=2 order=', $baseline) -ge $baseline}
    Menu-GroupTab 1 2
    Menu-FromEnd 3
    Wait-Rejected {(Read-RejectedLog).Contains('TAB_MENU action=UnsplitAll target=Group(1, 2)') -and (Read-RejectedLog).IndexOf('EDITOR active=2 order=', $baseline) -ge $baseline}
    Menu-Tab 2
    Menu-FromEnd 3
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR_SPLIT group=2 source=0 id=2 down=true moved=true')}
    Capture-Rejected '06-editor-split-move-down.png' $taskMain
    $secondary=Group-TabBounds 2 2
    [PushSmokeInput]::Click($taskMain,($secondary[0]+30),($secondary[1]+12))
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Key($taskMain,115,$false,$true)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Key($taskMain,84,$true,$true)
    Wait-Rejected {(Read-RejectedLog).LastIndexOf('EDITOR reopened id=2') -gt (Read-RejectedLog).LastIndexOf('EDITOR_SPLIT group=2')}

    Menu-Tab 2
    Menu-FromEnd 1
    $title='long_fixture_filename_02.rs'
    Wait-Rejected {(Find-Rejected $title) -ne [IntPtr]::Zero -and (Read-RejectedLog).Contains('EDITOR_WINDOW group=3 id=2 moved=false')}
    $floating=Find-Rejected $title
    $initial=[IO.File]::ReadAllText($file)
    Capture-Rejected '07-floating-tab.png' $floating
    [PushSmokeInput]::Key($floating,35,$false,$true)
    [PushSmokeInput]::Type($floating,'// floating edit')
    [PushSmokeInput]::Key($floating,83,$false,$true)
    Wait-Rejected {[IO.File]::ReadAllText($file) -eq ($initial+'// floating edit')}
    $floatingTab=Group-TabBounds 3 2
    [PushSmokeInput]::RightClick($floating,($floatingTab[0]+30),($floatingTab[1]+12))
    Start-Sleep -Milliseconds 130
    [PushSmokeInput]::Keys($floating,[int[]]@(35,38,38,38,38,38,38,38,13))
    Wait-Rejected { [PushSmokeInput]::FindOwned($taskProcess.Id,'Copy',$floating) -ne [IntPtr]::Zero }
    $copy=Find-Rejected 'Copy'
    [PushSmokeInput]::Keys($copy,[int[]]@(13))
    Wait-Rejected {(Find-Rejected 'Copy') -eq [IntPtr]::Zero}
    $primary=Tab-Bounds 2
    $baseline=(Read-RejectedLog).Length
    Drag-ToWindow $taskMain $primary $floating $floatingTab
    Wait-Rejected {(Read-RejectedLog).IndexOf('EDITOR closed id=2 order=', $baseline) -ge $baseline}
    $baseline=(Read-RejectedLog).Length
    Drag-ToWindow $floating $floatingTab $taskMain (Tab-Bounds 0)
    Wait-Rejected {(Find-Rejected $title) -eq [IntPtr]::Zero -and (Read-RejectedLog).IndexOf('EDITOR active=2 order=', $baseline) -ge $baseline}
    Wait-Rejected {(Tab-Bounds 2)[0] -lt (Tab-Bounds '18446744073709551614')[0]}
    $primary=Tab-Bounds 2
    [PushSmokeInput]::Drag($taskMain,($primary[0]+30),($primary[1]+12),-40,260)
    Wait-Rejected {(Find-Rejected $title) -ne [IntPtr]::Zero -and (Read-RejectedLog).Contains('EDITOR_WINDOW group=4 id=2 moved=true')}
    $floating=Find-Rejected $title
    $logTab=Tab-Bounds 0
    [PushSmokeInput]::Click($taskMain,($logTab[0]+18),($logTab[1]+12))
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Key($taskMain,84,$true,$true)
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR reopened id=1')}
    [PushSmokeInput]::Key($taskMain,84,$true,$true)
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR reopened id=7')}
    Menu-Tab 7
    Menu-FromEnd 2
    Wait-Rejected {(Read-RejectedLog).Contains('TAB_MENU action=Pin target=Editor(7)')}
    Wait-Rejected {(Tab-Bounds 7)[0] -lt (Tab-Bounds 1)[0]}
    Menu-Tab 1
    Menu-FromEnd 6
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR_SPLIT group=5 source=0 id=1 down=false moved=false')}
    $dock=Group-TabBounds 5 1
    $divider=$dock[0]-10
    [PushSmokeInput]::Drag($taskMain,$divider,220,($divider+70),220)
    Wait-Rejected {(Group-TabBounds 5 1)[0] -gt ($dock[0]+50)}
    $dock=Group-TabBounds 5 1
    $logTab=Tab-Bounds 0
    [PushSmokeInput]::Click($taskMain,($logTab[0]+18),($logTab[1]+12))
    Start-Sleep -Milliseconds 150
    $floatOrigin=[PushSmokeInput+Point]::new()
    if(-not [PushSmokeInput]::ClientToScreen($floating,[ref]$floatOrigin)){throw 'Cannot locate the detached editor.'}
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Key($floating,35,$false,$true)
    [PushSmokeInput]::Type($floating,' + exit')
    [void][PushSmokeInput]::SendMessageW($taskMain,0x10,[IntPtr]::Zero,[IntPtr]::Zero)
    if(-not $taskProcess.WaitForExit(10000)){throw 'The detached editor prevented project shutdown.'}
    if([IO.File]::ReadAllText($file) -ne ($initial+'// floating edit + exit')){throw 'Closing the project lost the floating editor draft.'}
    Stop-Rejected

    $layoutFile=Get-ChildItem (Join-Path $taskData 'projects') -Filter '*.editors.json' | Select-Object -First 1
    if(-not $layoutFile){throw 'The session file is missing.'}
    $session=Get-Content -LiteralPath $layoutFile.FullName -Raw|ConvertFrom-Json
    $layout=$session.layout
    if($layout.primary.selected -ne 0 -or -not ($layout.primary.tabs | Where-Object { $_.id -eq 7 -and $_.pinned })) {
        throw 'The session did not retain Log selection and the inactive pinned tab.'
    }
    # The previous release stored each detached window inside its only pane.
    $legacyWindow=$layout.windows.'4'
    if(-not $legacyWindow -or $legacyWindow.tree.Group -ne 4){throw 'The single detached pane was not saved.'}
    $layout.groups.'4'.window=$legacyWindow.bounds
    $layout.PSObject.Properties.Remove('windows')
    [IO.File]::WriteAllText($layoutFile.FullName,($session|ConvertTo-Json -Depth 40))
    $coldFile=Join-Path $taskRepo 'src/long_fixture_filename_07.rs'
    [IO.File]::WriteAllText($coldFile,"pub fn edited_while_closed() {}`n")
    Start-Rejected 'tree-tabs-restored' -WithoutProject
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR_SESSION restored files=3')}
    Wait-Rejected {
        $log=Read-RejectedLog
        $log.Contains('EDITOR_SESSION loaded id=1') -and $log.Contains('EDITOR_SESSION loaded id=2') -and (Find-Rejected $title) -ne [IntPtr]::Zero
    }
    if((Read-RejectedLog).Contains('EDITOR_SESSION loaded id=7')){throw 'The inactive file was read during startup.'}
    $restored=Group-TabBounds 5 1
    if([math]::Abs($restored[0]-$dock[0]) -gt 3){throw 'The divider position was not restored.'}
    $floating=Find-Rejected $title
    $restoredOrigin=[PushSmokeInput+Point]::new()
    if(-not [PushSmokeInput]::ClientToScreen($floating,[ref]$restoredOrigin) -or [math]::Abs($restoredOrigin.X-$floatOrigin.X) -gt 8 -or [math]::Abs($restoredOrigin.Y-$floatOrigin.Y) -gt 8){
        throw "The detached window moved from ($($floatOrigin.X), $($floatOrigin.Y)) to ($($restoredOrigin.X), $($restoredOrigin.Y))."
    }
    Capture-Rejected '08-restored-layout.png' $taskMain
    $cold=Tab-Bounds 7
    [PushSmokeInput]::Click($taskMain,($cold[0]+30),($cold[1]+12))
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR_SESSION loaded id=7')}
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Key($taskMain,35,$false,$true)
    [PushSmokeInput]::Type($taskMain,'// restored')
    [PushSmokeInput]::Key($taskMain,83,$false,$true)
    Wait-Rejected {[IO.File]::ReadAllText($coldFile) -eq "pub fn edited_while_closed() {}`n// restored"}
    [PushSmokeInput]::Key($taskMain,36,$false,$true)
    Key-Tree 39
    Stop-Rejected
    Start-Rejected 'tree-tabs-restored-active' -WithoutProject
    Wait-Rejected {
        $log=Read-RejectedLog
        $log.Contains('EDITOR_SESSION loaded id=7') -and $log.LastIndexOf('EDITOR active=7 order=') -gt $log.IndexOf('EDITOR_SESSION loaded id=7')
    }
    $cold=Tab-Bounds 7
    [PushSmokeInput]::Click($taskMain,($cold[0]+30),($cold[1]+12))
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Type($taskMain,'X')
    [PushSmokeInput]::Key($taskMain,83,$false,$true)
    Wait-Rejected {[IO.File]::ReadAllText($coldFile) -eq "pXub fn edited_while_closed() {}`n// restored"}

    [ordered]@{result='passed';fixture=$taskRepo;project_single_click_selects=$true;project_arrow_focus=$true;project_folder_keys=$true;project_chevron=$true;project_double_click_opens=$true;tab_wheel=$true;active_tab_reveal=$true;wheel_during_drag=$true;tab_context=$true;close_others=$true;pin=$true;pins_on_left=$true;close_unpinned=$true;reopen=$true;tab_copy_path=$true;directory_grouping=$true;changes_folder_keys=$true;changes_arrow_preview=$true;split_right=$true;resize_split=$true;change_orientation=$true;shared_undo_and_save=$true;move_between_groups=$true;unsplit_all=$true;split_and_move_down=$true;floating_edit_and_save=$true;floating_copy=$true;cross_window_drag=$true;drag_outside_opens_window=$true;floating_draft_on_exit=$true;session_restores_split_and_window=$true;session_restores_pin_and_log=$true;inactive_file_loaded_only_on_selection=$true;session_restores_active_tab_and_caret=$true}|ConvertTo-Json|Tee-Object -FilePath $taskResult
} catch {
    if($taskProcess -and -not $taskProcess.HasExited){Capture-Rejected 'failure.png' $taskMain}
    [ordered]@{result='failed';fixture=$taskRepo;error=$_.Exception.Message}|ConvertTo-Json|Set-Content -LiteralPath $taskResult
    throw
} finally {Stop-Rejected}
