$ErrorActionPreference='Stop'
if($env:RUSTGIT_ISOLATED_DESKTOP -ne '1'){
    & (Join-Path $PSScriptRoot 'native-desktop.ps1') -TestScript $PSCommandPath -OutputPath 'artifacts/diff-settings-native-isolated.log'
    if($LASTEXITCODE -ne 0){throw 'The isolated diff settings test failed. Read artifacts/diff-settings-native-isolated.log.'}
    return
}
$taskRoot=Split-Path -Parent $PSScriptRoot
$taskRepo=Join-Path $taskRoot ('.references/diff-settings-'+[guid]::NewGuid().ToString('N'))
$taskData=$taskRepo+'-app-data'
$artifactName=$env:RUSTGIT_DIFF_SETTINGS_ARTIFACT_NAME
if(-not $artifactName){$artifactName='diff-settings-smoke'}
if($artifactName -notmatch '^diff-settings[-a-zA-Z0-9]*$'){throw 'The settings artifact name must be a single diff-settings directory name.'}
$taskArtifacts=Join-Path $taskRoot ('artifacts/'+$artifactName)
[IO.Directory]::CreateDirectory($taskArtifacts)|Out-Null
[IO.Directory]::CreateDirectory($taskData)|Out-Null
$taskResult=Join-Path $taskArtifacts 'result.json'
[ordered]@{result='running';fixture=$taskRepo}|ConvertTo-Json|Set-Content -LiteralPath $taskResult
$env:RUSTGIT_TEST_CLIPBOARD_FILE=Join-Path $taskData 'clipboard.txt'
$taskPreferences=Join-Path $taskData 'diff-settings.json'
$taskExecutable=if($env:RUSTGIT_CLIPBOARD_TEST_EXECUTABLE){$env:RUSTGIT_CLIPBOARD_TEST_EXECUTABLE}else{Join-Path $taskRoot 'artifacts/clipboard-test-bin/ghostygit.exe'}
$taskExecutable=[IO.Path]::GetFullPath($taskExecutable)
if(-not $taskExecutable.StartsWith((Join-Path $taskRoot 'artifacts')+[IO.Path]::DirectorySeparatorChar,[StringComparison]::OrdinalIgnoreCase) -or -not (Test-Path -LiteralPath $taskExecutable -PathType Leaf)){throw 'The settings test executable must exist inside workspace artifacts.'}
& python (Join-Path $PSScriptRoot 'create-fixture.py') $taskRepo
if($LASTEXITCODE -ne 0){throw 'Cannot create the diff settings fixture.'}
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')
function Settings-Count([string]$Text){return [regex]::Matches((Read-RejectedLog),[regex]::Escape($Text)).Count}
function Settings-Pane([IntPtr]$Handle,[bool]$Right){
    $events=[regex]::Matches((Read-RejectedLog),"EDITOR_GUTTER x=([-\d.]+) y=([-\d.]+) width=([-\d.]+) line_height=([-\d.]+) first_row=\d+ first_y=[-\d.]+ rows=\d+ shaped=\d+ text_x=([-\d.]+) hwnd=$($Handle.ToInt64())\b")
    $found=@($events|Where-Object {($Right -and [double]$_.Groups[1].Value -gt 300) -or (-not $Right -and [double]$_.Groups[1].Value -lt 100)})
    if(-not $found.Count){return $null}
    $g=$found[-1].Groups
    return [pscustomobject]@{x=[int][double]$g[5].Value+24;y=[int][double]$g[2].Value+11}
}
function Settings-Menu([IntPtr]$Handle){
    $pane=Settings-Pane $Handle $true
    $before=Settings-Count 'EDITOR_DIFF_MENU row=0 '
    [PushSmokeInput]::RightClick($Handle,$pane.x,$pane.y)
    Wait-Rejected {(Find-Rejected 'Diff Context') -ne [IntPtr]::Zero -and (Settings-Count 'EDITOR_DIFF_MENU row=0 ') -gt $before}
    Start-Sleep -Milliseconds 100
    return Find-Rejected 'Diff Context'
}
function Settings-Choose([IntPtr]$Menu,[int]$Row){
    $y=6+24*$Row+12
    if($Row -ge 2){$y+=9};if($Row -ge 3){$y+=9}
    [PushSmokeInput]::Click($Menu,135,$y)
    Wait-Rejected {-not [PushSmokeInput]::IsWindow($Menu)}
    Start-Sleep -Milliseconds 100
}
function Settings-Check([IntPtr]$Handle,[int]$Row,[bool]$Enabled,[bool]$Checked){
    $menu=Settings-Menu $Handle
    $entries=[regex]::Matches((Read-RejectedLog),('EDITOR_DIFF_MENU row={0} label="[^"]+" enabled=(true|false) checked=(true|false)' -f $Row))
    if(-not $entries.Count -or $entries[-1].Groups[1].Value -ne $Enabled.ToString().ToLowerInvariant() -or $entries[-1].Groups[2].Value -ne $Checked.ToString().ToLowerInvariant()){throw "The latest menu state differs for row $Row."}
    [PushSmokeInput]::Key($menu,27)
    Wait-Rejected {-not [PushSmokeInput]::IsWindow($menu)}
}
function Settings-Navigation([IntPtr]$Handle,[bool]$Previous,[bool]$Next){
    Wait-Rejected {
        $events=[regex]::Matches((Read-RejectedLog),"EDITOR_DIFF_NAVIGATION hwnd=$($Handle.ToInt64()) previous=(true|false) next=(true|false)")
        $events.Count -gt 0 -and $events[-1].Groups[1].Value -eq $Previous.ToString().ToLowerInvariant() -and $events[-1].Groups[2].Value -eq $Next.ToString().ToLowerInvariant()
    }
}
function Settings-Start([string]$Name){
    [IO.File]::WriteAllText($taskMainPath,$memory.ToString())
    Start-Rejected $Name $taskExecutable
    if(-not (Read-RejectedLog).Contains('CLIPBOARD test_provider=enabled gpui_test_support=false')){throw 'The settings test requires native-tests without GPUI test-support.'}
    [PushSmokeInput]::Click($taskMain,165,160)
    [PushSmokeInput]::Key($taskMain,115)
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR_INPUT focused=true read_only=false')}
    [PushSmokeInput]::Key($taskMain,35,$false,$true)
    [PushSmokeInput]::Type($taskMain,'!')
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR changed id=1 dirty=true')}
    [IO.File]::WriteAllText($taskMainPath,$disk.ToString())
    Wait-Rejected {(Find-Rejected 'File Cache Conflict') -ne [IntPtr]::Zero}
    Start-Sleep -Milliseconds 200
    [PushSmokeInput]::Keys((Find-Rejected 'File Cache Conflict'),[int[]]@(9,9,13))
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR_CONFLICT diff_ready revision=1 changes=3')}
    $script:comparison=Find-Rejected ('File Cache Conflict '+$taskMainPath)
    Wait-Rejected {(Settings-Pane $comparison $true) -and (Settings-Pane $comparison $false)}
}
function Settings-Clipboard([IntPtr]$Parent=$comparison) {
    Settings-Choose (Settings-Menu $Parent) 2
    Wait-Rejected {[PushSmokeInput]::FindOwned($taskProcess.Id,'Clipboard vs main.rs',$Parent) -ne [IntPtr]::Zero}
    $handle=[PushSmokeInput]::FindOwned($taskProcess.Id,'Clipboard vs main.rs',$Parent)
    Wait-Rejected {(Settings-Pane $handle $true) -and (Read-RejectedLog).Contains("hwnd=$($handle.ToInt64())")}
    Start-Sleep -Milliseconds 250
    return $handle
}
function Settings-Close {
    [PushSmokeInput]::Key($comparison,27)
    Wait-Rejected {(Find-Rejected 'File Cache Conflict') -ne [IntPtr]::Zero -and -not [PushSmokeInput]::IsWindow($comparison) -and [PushSmokeInput]::IsWindowEnabled((Find-Rejected 'File Cache Conflict'))}
    $question=Find-Rejected 'File Cache Conflict'
    # Cancel returns focus to Show Difference, as in the reference dialog.
    [PushSmokeInput]::Key($question,9,$true)
    [PushSmokeInput]::Key($question,9,$true)
    [PushSmokeInput]::Key($question,13)
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR_CONFLICT load id=1 success=true') -and (Find-Rejected 'File Cache Conflict') -eq [IntPtr]::Zero}
    [void][PushSmokeInput]::SendMessageW($taskMain,0x10,[IntPtr]::Zero,[IntPtr]::Zero)
    if(-not $taskProcess.WaitForExit(5000) -or $taskProcess.ExitCode -ne 0 -or -not $taskCopy.Wait(5000)){throw 'The settings fixture did not close normally.'}
    if(-not (Read-RejectedLog).Contains('DIFF_SETTINGS shutdown_saved') -and -not (Read-RejectedLog).Contains('DIFF_SETTINGS shutdown_error=')){throw 'The global settings shutdown callback did not run.'}
    Stop-Rejected
}
try {
    $taskMainPath=Join-Path $taskRepo 'src/main.rs'
    $disk=[Text.StringBuilder]::new();$memory=[Text.StringBuilder]::new()
    foreach($line in 1..200){
        $text=('Reference settings line {0:000}' -f $line)+"`n"
        [void]$disk.Append($text)
        if($line -lt 121 -or $line -gt 140){[void]$memory.Append($text)}
        if($line -eq 40){foreach($added in 1..60){[void]$memory.Append(('Inserted settings line {0:000}' -f $added)+"`n")}}
    }
    [IO.File]::WriteAllText($env:RUSTGIT_TEST_CLIPBOARD_FILE,$disk.ToString())
    $index=[Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index')))
    $head=Test-RejectedGit $taskRepo @('rev-parse','HEAD')
    Settings-Start 'diff-settings-first'
    Settings-Navigation $comparison $false $true
    $pane=Settings-Pane $comparison $true
    [PushSmokeInput]::Click($comparison,$pane.x,$pane.y)
    [PushSmokeInput]::Key($comparison,36,$false,$true)
    [PushSmokeInput]::Keys($comparison,[int[]]@(1..41|ForEach-Object {40}))
    Settings-Navigation $comparison $false $true
    $pane=Settings-Pane $comparison $false
    [PushSmokeInput]::Click($comparison,$pane.x,$pane.y)
    [PushSmokeInput]::Key($comparison,36,$false,$true)
    [PushSmokeInput]::Keys($comparison,[int[]]@(1..41|ForEach-Object {40}))
    Settings-Navigation $comparison $true $true
    [PushSmokeInput]::Key($comparison,35,$false,$true)
    Settings-Navigation $comparison $true $false
    Capture-Rejected '01-navigation-at-end.png' $comparison
    Settings-Choose (Settings-Menu $comparison) 5
    $clip=Settings-Clipboard
    Settings-Choose (Settings-Menu $clip) 5
    Settings-Choose (Settings-Menu $clip) 3
    Settings-Choose (Settings-Menu $clip) 4
    Wait-Rejected {(Read-RejectedLog).Contains('EDITOR_DIFF_SETTINGS place=Default aligned=true sync=false') -and (Read-RejectedLog).Contains('EDITOR_PROJECTION read_only=true logical_rows=201 visual_rows=261 padding=1')}
    Settings-Check $clip 5 $false $true
    Capture-Rejected '02-aligned-child-and-owner.png' $clip
    $nested=Settings-Clipboard $clip
    Settings-Choose (Settings-Menu $nested) 4
    Settings-Choose (Settings-Menu $nested) 5
    Settings-Choose (Settings-Menu $nested) 3
    Settings-Check $nested 3 $true $false
    [PushSmokeInput]::Key($nested,27)
    Wait-Rejected {-not [PushSmokeInput]::IsWindow($nested) -and [PushSmokeInput]::IsWindowEnabled($clip)}
    Settings-Check $clip 3 $true $false
    Settings-Check $clip 5 $true $true
    $expandedBefore=Settings-Count 'EDITOR_FOLD_EXPAND side=1 group=0 caret=Some(0)'
    $pane=Settings-Pane $clip $true
    [PushSmokeInput]::Click($clip,$pane.x,$pane.y)
    [PushSmokeInput]::Key($clip,36,$false,$true)
    Wait-Rejected {(Settings-Count 'EDITOR_FOLD_EXPAND side=1 group=0 caret=Some(0)') -gt $expandedBefore}
    Settings-Choose (Settings-Menu $clip) 3
    Settings-Choose (Settings-Menu $clip) 5
    Settings-Choose (Settings-Menu $clip) 4
    if((Settings-Count 'DIFF_SETTINGS loaded ') -ne 1){throw 'A nested window loaded a second settings controller.'}
    [PushSmokeInput]::Key($clip,27)
    Wait-Rejected {-not [PushSmokeInput]::IsWindow($clip)}
    Settings-Check $comparison 4 $true $true
    Settings-Close
    $saved=Get-Content -LiteralPath $taskPreferences -Raw|ConvertFrom-Json
    if(-not $saved.aligned -or $saved.collapsed[0] -or -not $saved.collapsed[1] -or (Get-Content $taskPreferences -Raw).Contains('sync')){throw 'The saved diff settings have incorrect scope or include transient sync.'}
    Settings-Start 'diff-settings-second'
    if(-not (Read-RejectedLog).Contains('DIFF_SETTINGS loaded aligned=true default_collapsed=false blank_collapsed=true sync_reset=true')){throw 'Restart did not restore the saved alignment and place defaults.'}
    Settings-Choose (Settings-Menu $comparison) 4
    Settings-Check $comparison 5 $true $true
    $clip=Settings-Clipboard
    Settings-Check $clip 3 $true $true
    Settings-Check $clip 5 $true $true
    [PushSmokeInput]::Key($clip,27)
    Wait-Rejected {-not [PushSmokeInput]::IsWindow($clip)}
    Settings-Choose (Settings-Menu $comparison) 3
    Settings-Close
    Settings-Start 'diff-settings-default-restart'
    if(-not (Read-RejectedLog).Contains('DIFF_SETTINGS loaded aligned=false default_collapsed=true blank_collapsed=true sync_reset=true')){throw 'Restart did not preserve the DEFAULT expansion setting.'}
    Settings-Check $comparison 3 $true $true
    Settings-Check $comparison 5 $true $true
    Settings-Close
    [IO.File]::WriteAllText($taskPreferences,'damaged settings')
    Settings-Start 'diff-settings-damaged'
    Settings-Choose (Settings-Menu $comparison) 4
    Wait-Rejected {(Read-RejectedLog).Contains('DIFF_SETTINGS save_error=')}
    Settings-Close
    if([IO.File]::ReadAllText($taskPreferences) -ne 'damaged settings'){throw 'The settings writer replaced a damaged file.'}
    if([Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index'))) -ne $index -or (Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $head){throw 'Diff settings changed the index or HEAD.'}
    [ordered]@{result='passed';fixture=$taskRepo;executable=$taskExecutable;executable_sha256=(Get-FileHash -LiteralPath $taskExecutable).Hash;native_tests=$true;gpui_test_support=$false;navigation_focus=$true;navigation_end_disabled=$true;live_alignment=$true;live_sync=$true;separate_places=$true;shared_default_preserves_existing_folds=$true;restart_alignment=$true;restart_collapse=$true;sync_is_transient=$true;damaged_file_preserved=$true;shutdown_flush=$true;system_clipboard_untouched=$true;index_head_preserved=$true}|ConvertTo-Json|Tee-Object -FilePath $taskResult
} catch {
    if($taskProcess -and -not $taskProcess.HasExited -and $comparison -and [PushSmokeInput]::IsWindow($comparison)){Capture-Rejected 'failure.png' $comparison}
    [ordered]@{result='failed';fixture=$taskRepo;error=$_.Exception.Message}|ConvertTo-Json|Set-Content -LiteralPath $taskResult
    throw
} finally {
    if($taskProcess -and -not $taskProcess.HasExited){
        foreach($title in @('Diff Context','Clipboard vs main.rs',('File Cache Conflict '+$taskMainPath),'File Cache Conflict')){$window=Find-Rejected $title;if($window -ne [IntPtr]::Zero){[PushSmokeInput]::Key($window,27)}}
    }
    Stop-Rejected
}
