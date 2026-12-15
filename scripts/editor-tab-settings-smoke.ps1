$ErrorActionPreference='Stop'
if($env:RUSTGIT_ISOLATED_DESKTOP -ne '1'){
    & (Join-Path $PSScriptRoot 'native-desktop.ps1') -TestScript $PSCommandPath -OutputPath 'artifacts/editor-tab-settings-native.log'
    if($LASTEXITCODE -ne 0){throw 'The native editor tab settings test failed.'}
    return
}

$taskRoot=Split-Path -Parent $PSScriptRoot
$taskRepo=Join-Path $taskRoot ('.references/editor-tab-settings-'+[guid]::NewGuid().ToString('N'))
$taskData=$taskRepo+'-app-data'
$taskArtifacts=Join-Path $taskRoot 'artifacts/editor-tab-settings-smoke'
[IO.Directory]::CreateDirectory($taskArtifacts)|Out-Null
$taskResult=Join-Path $taskArtifacts 'result.json'
$settingsFile=Join-Path $taskData 'editor-tabs.json'
& python (Join-Path $PSScriptRoot 'create-fixture.py') $taskRepo
if($LASTEXITCODE -ne 0){throw 'Cannot create the editor tab settings fixture.'}
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')

function Area([string]$Pattern) {
    $found=[regex]::Matches((Read-RejectedLog),$Pattern+' x=([\d.-]+) y=([\d.-]+) width=([\d.]+) height=([\d.]+)')
    if($found.Count){return [int[]]@(1..4|ForEach-Object{[math]::Round([double]$found[-1].Groups[$_].Value)})}
    return $null
}
function Open-ProjectFile([string]$Name,[int]$Inset,[switch]$Double){
    $pattern='PROJECT_ROW index=\d+ path=' + [regex]::Escape(($Name|ConvertTo-Json -Compress)) + ' directory=(?:true|false) expanded=(?:true|false)'
    Wait-Rejected {$null -ne (Area $pattern)}
    $row=Area $pattern
    [PushSmokeInput]::Click($taskMain,($row[0]+$Inset),($row[1]+12))
    if($Double){Start-Sleep -Milliseconds 66;[PushSmokeInput]::Click($taskMain,($row[0]+$Inset),($row[1]+12))}
}
function Open-TabMenu([string]$Pattern){
    $area=Area $Pattern
    [PushSmokeInput]::RightClick($taskMain,($area[0]+30),($area[1]+12))
    Start-Sleep -Milliseconds 140
}
function Open-Settings {
    Open-TabMenu 'EDITOR_TAB id=1'
    [PushSmokeInput]::Keys($taskMain,[int[]]@(35,13))
    Wait-Rejected {(Find-Rejected 'Settings') -ne [IntPtr]::Zero}
    return (Find-Rejected 'Settings')
}
function Read-Settings {
    if(Test-Path -LiteralPath $settingsFile){return (Get-Content -Raw -LiteralPath $settingsFile|ConvertFrom-Json)}
    return $null
}

try {
    Start-Rejected 'tab-settings' -FileLog
    [PushSmokeInput]::Click($taskMain,19,103)
    Open-ProjectFile 'README.md' 78 -Double
    Wait-Rejected {$null -ne (Area 'EDITOR_TAB id=1')}
    Open-ProjectFile 'src' 40
    Open-ProjectFile "src$([IO.Path]::DirectorySeparatorChar)main.rs" 90 -Double
    Wait-Rejected {$null -ne (Area 'EDITOR_TAB id=2')}
    $top=Area 'EDITOR_TAB id=1'
    Open-TabMenu 'EDITOR_TAB id=2'
    [PushSmokeInput]::Keys($taskMain,[int[]]@(35,38,13))
    Wait-Rejected {(Find-Rejected 'main.rs') -ne [IntPtr]::Zero -and $null -ne (Area 'EDITOR_GROUP_TAB group=1 id=2')}
    $floating=Find-Rejected 'main.rs'
    $dialog=Open-Settings
    Capture-Rejected '01-appearance.png' $dialog
    if([PushSmokeInput]::IsWindowEnabled($taskMain)){throw 'The settings dialog did not attach to its owner.'}
    [PushSmokeInput]::Click($dialog,255,142)
    [PushSmokeInput]::Keys($dialog,[int[]]@(27))
    Wait-Rejected {(Find-Rejected 'Settings') -eq [IntPtr]::Zero}
    if((Test-Path -LiteralPath $settingsFile) -or (Area 'EDITOR_TAB id=1')[1] -ne $top[1]){throw 'Cancel applied the settings draft.'}

    $dialog=Open-Settings
    [PushSmokeInput]::Click($dialog,255,142)
    [PushSmokeInput]::Click($dialog,110,202)
    [PushSmokeInput]::Click($dialog,125,230)
    [PushSmokeInput]::Click($dialog,198,346)
    Capture-Rejected '02-draft.png' $dialog
    [PushSmokeInput]::Click($dialog,611,453)
    Wait-Rejected { $saved=Read-Settings; $saved -and $saved.placement -eq 'Bottom' -and -not $saved.icons -and -not $saved.extensions -and $saved.close_button -eq 'Left' }
    if((Find-Rejected 'Settings') -eq [IntPtr]::Zero){throw 'Apply closed the settings dialog.'}
    [PushSmokeInput]::Keys($dialog,[int[]]@(27))
    Wait-Rejected { (Find-Rejected 'Settings') -eq [IntPtr]::Zero -and (Area 'EDITOR_TAB id=1')[1] -gt 800 -and (Area 'EDITOR_GROUP_TAB group=1 id=2')[1] -gt 550 }
    $bottom=Area 'EDITOR_TAB id=1'
    if($bottom[2] -ge ($top[2]-20)){throw 'Hiding the extension and icon did not reduce the tab width.'}
    Capture-Rejected '03-bottom-tabs.png' $taskMain
    Capture-Rejected '04-detached-bottom-tabs.png' $floating
    Stop-Rejected

    Start-Rejected 'tab-settings-restored' -FileLog -WithoutProject
    Wait-Rejected {
        $area=Area 'EDITOR_TAB id=1'
        $detached=Area 'EDITOR_GROUP_TAB group=1 id=2'
        $null -ne $area -and $null -ne $detached -and $area[1] -gt 800 -and $detached[1] -gt 550
    }
    $floating=Find-Rejected 'main.rs'
    $detached=Area 'EDITOR_GROUP_TAB group=1 id=2'
    [PushSmokeInput]::Click($floating,($detached[0]+16),($detached[1]+12))
    Wait-Rejected {(Find-Rejected 'main.rs') -eq [IntPtr]::Zero}
    $dialog=Open-Settings
    [PushSmokeInput]::Click($dialog,322,142)
    [PushSmokeInput]::Keys($dialog,[int[]]@(13))
    Wait-Rejected { (Find-Rejected 'Settings') -eq [IntPtr]::Zero -and (Read-Settings).placement -eq 'Hidden' -and (Area 'EDITOR_TAB id=0')[1] -lt 100 }
    Capture-Rejected '05-hidden-file-tabs.png' $taskMain
    Open-TabMenu 'EDITOR_TAB id=0'
    [PushSmokeInput]::Keys($taskMain,[int[]]@(35,13))
    Wait-Rejected {(Find-Rejected 'Settings') -ne [IntPtr]::Zero}
    $dialog=Find-Rejected 'Settings'
    [PushSmokeInput]::Click($dialog,204,142)
    [PushSmokeInput]::Keys($dialog,[int[]]@(13))
    Wait-Rejected { (Find-Rejected 'Settings') -eq [IntPtr]::Zero -and (Read-Settings).placement -eq 'Top' -and (Area 'EDITOR_TAB id=1')[1] -lt 100 }
    [ordered]@{result='passed'; fixture=$taskRepo; context_settings=$true; cancel_keeps_saved_state=$true; apply_stays_open=$true; bottom_tabs=$true; detached_tabs=$true; left_close_button=$true; preferences_restored=$true; hidden_file_tabs=$true; hidden_tabs_reenabled_from_log=$true} |
        ConvertTo-Json | Tee-Object -FilePath $taskResult
} catch {
    if($taskProcess -and -not $taskProcess.HasExited){
        $settings=Find-Rejected 'Settings'
        if($settings -ne [IntPtr]::Zero){Capture-Rejected 'settings-failure.png' $settings}
        Capture-Rejected 'failure.png' $taskMain
    }
    [ordered]@{result='failed';fixture=$taskRepo;error=$_.Exception.Message}|ConvertTo-Json|Set-Content -LiteralPath $taskResult
    throw
} finally { Stop-Rejected }
