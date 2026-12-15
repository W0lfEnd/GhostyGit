$ErrorActionPreference='Stop'
if($env:RUSTGIT_ISOLATED_DESKTOP -ne '1'){
    & (Join-Path $PSScriptRoot 'native-desktop.ps1') -TestScript $PSCommandPath -OutputPath 'artifacts/reference-caret-isolated.log'
    if($LASTEXITCODE -ne 0){throw 'The isolated reference probe failed. Read artifacts/reference-caret-isolated.log.'}
    return
}
$taskRoot=Split-Path -Parent $PSScriptRoot
$taskArtifacts=Join-Path $taskRoot 'artifacts/reference-caret'
[IO.Directory]::CreateDirectory($taskArtifacts)|Out-Null
$taskMetadata=Get-Content (Join-Path $taskRoot 'artifacts/live-reference.json') -Raw|ConvertFrom-Json
$taskExecutable=Join-Path $taskRoot '.references/runtime/rebased-1.1.24/bin/rebased64.exe'
if($taskMetadata.executable -ne $taskExecutable){throw 'The reference executable does not match the workspace runtime.'}
if(-not [IO.Path]::GetFullPath($taskMetadata.repository).StartsWith((Join-Path $taskRoot '.references')+[IO.Path]::DirectorySeparatorChar,[StringComparison]::OrdinalIgnoreCase)){throw 'The reference project must be a workspace fixture.'}
. (Join-Path $PSScriptRoot 'native-input.ps1')
$taskProfile=Join-Path $taskRoot '.references/reference-caret-profile'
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
    $oracle=Ref-Probe 'caret-oracle' 'caret-oracle'
    if($oracle.Count -lt 40){throw 'The caret oracle did not return enough states.'}
    $focused=Ref-Probe 'focused-undo-oracle' 'focused-undo-oracle'
    $null=Ref-Probe 'exit-reference' ''
    if(-not $taskApp.WaitForExit(15000)){throw 'The reference did not exit normally.'}
    $verified=& python (Join-Path $PSScriptRoot 'caret-oracle.py')
    if($LASTEXITCODE -ne 0){throw 'The native caret states differ from the recorded fixture.'}
    $counts=$verified|ConvertFrom-Json
    $focusedVerified=& python (Join-Path $PSScriptRoot 'focused-undo-oracle.py')
    if($LASTEXITCODE -ne 0){throw 'The focused undo states differ from the recorded fixture.'}
    $focusedCounts=$focusedVerified|ConvertFrom-Json
    [ordered]@{result='passed';process_id=$taskApp.Id;cases=$focusedCounts.cases;states=$focusedCounts.states}|ConvertTo-Json|Set-Content -LiteralPath (Join-Path $taskArtifacts 'focused-result.json')
    [ordered]@{result='passed';process_id=$taskApp.Id;cases=$counts.cases;states=$counts.states;focused_cases=$focusedCounts.cases;focused_states=$focusedCounts.states}|ConvertTo-Json|Tee-Object -FilePath (Join-Path $taskArtifacts 'result.json')
} catch {
    [ordered]@{result='failed';error=$_.Exception.Message}|ConvertTo-Json|Set-Content -LiteralPath (Join-Path $taskArtifacts 'result.json')
    throw
} finally {
    if($taskApp -and -not $taskApp.HasExited){
        foreach($mode in @('exit-reference')){try{$null=Ref-Probe $mode ''}catch{}}
        if(-not $taskApp.WaitForExit(15000)){throw 'The isolated reference remains open. Preserve its process for inspection.'}
    }
}
