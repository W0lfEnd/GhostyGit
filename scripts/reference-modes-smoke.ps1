$ErrorActionPreference='Stop'
if($env:RUSTGIT_ISOLATED_DESKTOP -ne '1'){
    & (Join-Path $PSScriptRoot 'native-desktop.ps1') -TestScript $PSCommandPath -OutputPath 'artifacts/reference-modes-isolated.log'
    if($LASTEXITCODE -ne 0){throw 'The isolated reference probe failed. Read artifacts/reference-modes-isolated.log.'}
    return
}
$taskRoot=Split-Path -Parent $PSScriptRoot
$taskArtifacts=Join-Path $taskRoot 'artifacts/reference-modes'
[IO.Directory]::CreateDirectory($taskArtifacts)|Out-Null
$taskMetadata=Get-Content (Join-Path $taskRoot 'artifacts/live-reference.json') -Raw|ConvertFrom-Json
$taskExecutable=Join-Path $taskRoot '.references/runtime/rebased-1.1.24/bin/rebased64.exe'
if($taskMetadata.executable -ne $taskExecutable){throw 'The reference executable does not match the workspace runtime.'}
if(-not [IO.Path]::GetFullPath($taskMetadata.repository).StartsWith((Join-Path $taskRoot '.references')+[IO.Path]::DirectorySeparatorChar,[StringComparison]::OrdinalIgnoreCase)){throw 'The reference project must be a workspace fixture.'}
. (Join-Path $PSScriptRoot 'native-input.ps1')
$taskProfile=Join-Path $taskRoot '.references/reference-modes-profile'
[IO.Directory]::CreateDirectory((Join-Path $taskProfile 'config/options'))|Out-Null
$taskGeneral=Join-Path $taskProfile 'config/options/ide.general.xml'
if(-not (Test-Path -LiteralPath $taskGeneral)){
    '<application><component name="GeneralSettings"><option name="showTipsOnStartup" value="false" /></component></application>'|Set-Content -LiteralPath $taskGeneral -Encoding utf8
}
$taskProperties=Join-Path $taskProfile 'idea.properties'
$taskProfilePath=$taskProfile.Replace('\','/')
@("idea.config.path=$taskProfilePath/config","idea.system.path=$taskProfilePath/system","idea.plugins.path=$taskProfilePath/plugins","idea.log.path=$taskProfilePath/log","idea.initially.ask.config=never")|Set-Content -LiteralPath $taskProperties -Encoding utf8
function Ref-Probe([string]$Mode,[string]$Phase){
    $output=& (Join-Path $PSScriptRoot 'reference-ui-probe.ps1') -ProcessId $taskApp.Id -Mode $Mode
    if($Phase){$output|Set-Content -LiteralPath (Join-Path $taskArtifacts ($Phase+'.txt'))}
    if($LASTEXITCODE -ne 0 -or $output -match '^ERROR '){throw "The reference probe failed: $Mode"}
    return $output
}
function Ref-Mode {
    $text=Ref-Probe 'inventory' ''
    $mode=[regex]::Match(($text -join "`n"),'REF_MODE aligned=(true|false) sync=(true|false) expanded=(true|false)')
    if(-not $mode.Success){throw 'The reference diff mode is unavailable.'}
    return [pscustomobject]@{aligned=$mode.Groups[1].Value -eq 'true';sync=$mode.Groups[2].Value -eq 'true';expanded=$mode.Groups[3].Value -eq 'true'}
}
function Ref-Toggle([string]$Mode,[string]$Phase){
    $null=Ref-Probe 'conflict-popup-right' ''
    $null=Ref-Probe $Mode $Phase
}
function Ref-Capture([string]$Name){
    $windows=& (Join-Path $PSScriptRoot 'reference-key.ps1') -ProcessId $taskApp.Id -ListOnly
    $match=[regex]::Match(($windows -join "`n"),'(?m)^(\d+) \| File Cache Conflict .+$')
    if(-not $match.Success){throw 'The reference comparison window is unavailable.'}
    & (Join-Path $PSScriptRoot 'capture-window.ps1') -ProcessId $taskApp.Id -WindowHandle ([long]$match.Groups[1].Value) -OutputPath (Join-Path $taskArtifacts ($Name+'.png'))
}
$taskApp=$null
try {
    $running=@(Get-Process -Name rebased64 -ErrorAction SilentlyContinue | Where-Object {$_.Path -eq $taskExecutable})
    if($running.Count){throw 'A workspace reference is already running. Close that fixture before this test.'}
    $info=[Diagnostics.ProcessStartInfo]::new();$info.FileName=$taskExecutable;$info.ArgumentList.Add($taskMetadata.repository);$info.UseShellExecute=$false
    $info.Environment['REBASED_PROPERTIES']=$taskProperties
    $info.Environment['IDEA_PROPERTIES']=$taskProperties
    $taskApp=[Diagnostics.Process]::Start($info)
    $projectOpened=$false
    [ordered]@{process_id=$taskApp.Id;executable=$taskExecutable;profile=$taskProfile}|ConvertTo-Json|Set-Content -LiteralPath (Join-Path $taskArtifacts 'process.json')
    for($attempt=0;$attempt -lt 400;$attempt++){
        if($taskApp.HasExited){throw 'The reference exited during startup.'}
        $taskApp.Refresh()
        if($attempt -gt 0 -and $attempt % 50 -eq 0){
            try {
                $startup=Ref-Probe 'inventory' '00-startup'
                if($startup -match "^WINDOW .*Trust and Open Project 'push-fixture'"){$null=Ref-Probe 'preview-reference' '00-preview'}
                if($startup -match '^WINDOW com\.intellij\.openapi\.wm\.impl\.IdeFrameImpl push-fixture'){$projectOpened=$true}
            } catch {}
        }
        if($projectOpened){break}
        Start-Sleep -Milliseconds 100
    }
    if(-not $projectOpened){$null=Ref-Probe 'inventory' '00-startup';throw 'The reference project did not open.'}
    $oracle=Ref-Probe 'range-marker-oracle' '05-range-marker-oracle'
    if($oracle.Count -ne 2353){throw 'The range marker oracle has an unexpected case count.'}
    $null=Ref-Probe 'file-conflict-scroll' ''
    $null=Ref-Probe 'file-conflict-diff' ''
    $null=Ref-Probe 'resize-file-conflict-diff' ''
    $initial=Ref-Mode
    if($initial.aligned){Ref-Toggle 'toggle-align-menu' ''}
    if(-not $initial.expanded){Ref-Toggle 'toggle-collapse-menu' ''}
    $null=Ref-Probe 'scroll-diff-left' '01-default'
    Ref-Capture '01-default'
    Ref-Toggle 'toggle-align-menu' '02-aligned'
    $alignedSnapshot=Ref-Probe 'scroll-diff-right' '02-aligned-scrolled'
    $alignedOffsets=[regex]::Matches(($alignedSnapshot -join "`n"),'EDITOR viewer=.* visible=java\.awt\.Rectangle\[x=\d+,y=(\d+),')
    if($alignedOffsets.Count -ne 2 -or $alignedOffsets[0].Groups[1].Value -ne $alignedOffsets[1].Groups[1].Value){throw 'The aligned reference editors have different vertical offsets.'}
    Ref-Capture '02-aligned'
    $null=Ref-Probe 'conflict-popup-right' '02-aligned-menu'
    $null=Ref-Probe 'dismiss' ''
    Ref-Toggle 'toggle-align-menu' ''
    Ref-Toggle 'toggle-collapse-menu' ''
    $null=Ref-Probe 'scroll-diff-top' '03-collapsed'
    Ref-Capture '03-collapsed'
    $expanded=Ref-Probe 'expand-conflict-fold-left' '04-expanded-once'
    $expandedRows=[regex]::Matches(($expanded -join "`n"),'REF_ROW writable=(true|false) row=40 y=(\d+)')
    if($expandedRows.Count -ne 2 -or @($expandedRows | Where-Object {$_.Groups[2].Value -ne '198'}).Count){throw 'The reference did not reveal four paired context lines.'}
    Ref-Capture '04-expanded-once'
    Ref-Toggle 'toggle-collapse-menu' ''
    if($initial.aligned){Ref-Toggle 'toggle-align-menu' ''}
    if(-not $initial.expanded){Ref-Toggle 'toggle-collapse-menu' ''}
    $restored=Ref-Mode
    if($restored.aligned -ne $initial.aligned -or $restored.expanded -ne $initial.expanded -or $restored.sync -ne $initial.sync){throw 'The reference settings did not restore.'}
    $null=Ref-Probe 'file-conflict-save-memory' ''
    $null=Ref-Probe 'exit-reference' ''
    if(-not $taskApp.WaitForExit(15000)){throw 'The reference did not exit normally.'}
    [ordered]@{result='passed';process_id=$taskApp.Id;initial_modes=$initial;aligned_scroll_pixel_match=$true;settings_restored=$true}|ConvertTo-Json|Tee-Object -FilePath (Join-Path $taskArtifacts 'result.json')
} catch {
    [ordered]@{result='failed';error=$_.Exception.Message}|ConvertTo-Json|Set-Content -LiteralPath (Join-Path $taskArtifacts 'result.json')
    throw
} finally {
    if($taskApp -and -not $taskApp.HasExited){
        foreach($mode in @('dismiss','file-conflict-save-memory','exit-reference')){try{$null=Ref-Probe $mode ''}catch{}}
        if(-not $taskApp.WaitForExit(15000)){throw 'The isolated reference remains open. Preserve its process for inspection.'}
    }
}
