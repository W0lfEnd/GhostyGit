$ErrorActionPreference = 'Stop'
if ($env:RUSTGIT_ISOLATED_DESKTOP -ne '1') {
    & (Join-Path $PSScriptRoot 'native-desktop.ps1') -TestScript $PSCommandPath -OutputPath 'artifacts/startup-native-isolated.log'
    if ($LASTEXITCODE -ne 0) { throw 'The isolated startup test failed. Read artifacts/startup-native-isolated.log.' }
    return
}

$taskRoot = Split-Path -Parent $PSScriptRoot
$taskRepo = Join-Path $taskRoot ('.references/startup-' + [guid]::NewGuid().ToString('N'))
$taskData = $taskRepo + '-app-data'
$taskArtifacts = Join-Path $taskRoot 'artifacts/startup-smoke'
[IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
$taskResult = Join-Path $taskArtifacts 'result.json'
[ordered]@{result='running'; fixture=$taskRepo} | ConvertTo-Json | Set-Content -LiteralPath $taskResult

& python (Join-Path $PSScriptRoot 'create-fixture.py') $taskRepo
if ($LASTEXITCODE -ne 0) { throw 'Cannot create the startup fixture.' }
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')

$recent = Join-Path $taskData 'recent-projects.json'
$projectTitle = "$(Split-Path -Leaf $taskRepo) — GhostyGit"
$taskProcess = $null
try {
    Start-Rejected 'first-start' -WithoutProject
    Wait-Rejected { (Read-RejectedLog).Contains('STARTUP welcome') }
    if ((Find-Rejected 'GhostyGit') -ne $taskMain) { throw 'The welcome window has an unexpected title.' }
    if (Test-Path -LiteralPath $recent) { throw 'First start recorded a repository.' }
    Capture-Rejected '01-welcome.png' $taskMain
    Stop-Rejected

    $null = Test-RejectedGit $taskRepo @('reset','--hard','HEAD')
    foreach ($name in @('notes.txt','src/new_file.rs')) {
        Remove-Item -LiteralPath (Join-Path $taskRepo $name)
    }
    [IO.Directory]::CreateDirectory((Join-Path $taskRepo 'aaa-empty')) | Out-Null
    [IO.Directory]::CreateDirectory((Join-Path $taskRepo 'aab-folder')) | Out-Null
    [IO.File]::WriteAllText((Join-Path $taskRepo 'aab-folder/child.txt'), 'test')
    $null = Test-RejectedGit $taskRepo @('add','aab-folder/child.txt')
    $null = Test-RejectedGit $taskRepo @('commit','-m','Add a nonempty folder')
    $head = Test-RejectedGit $taskRepo @('rev-parse','HEAD')

    Start-Rejected 'open-project'
    Wait-Rejected { (Find-Rejected $projectTitle) -eq $taskMain }
    Wait-Rejected { Test-Path -LiteralPath $recent }
    $projects = @(Get-Content -LiteralPath $recent -Raw | ConvertFrom-Json)
    if ($projects[0].path.Replace('/','\') -ne $taskRepo) { throw 'The last project was not recorded.' }
    Stop-Rejected

    Start-Rejected 'restore-project' -WithoutProject
    Wait-Rejected { (Read-RejectedLog).Contains("first_id=$head") }
    Wait-Rejected { (Find-Rejected $projectTitle) -eq $taskMain }
    if ((Read-RejectedLog).Contains('STARTUP welcome')) { throw 'Restore showed the welcome screen.' }
    Capture-Rejected '02-restored-clean.png' $taskMain

    [PushSmokeInput]::AltKey($taskMain,49)
    Wait-Rejected { (Read-RejectedLog).Contains('PROJECT directory="" offset=0') }
    Start-Sleep -Milliseconds 250
    [PushSmokeInput]::Keys($taskMain,[int[]]@(40,13,13))
    Start-Sleep -Milliseconds 250
    if ((Read-RejectedLog).Contains('PROJECT directory="aaa-empty"')) { throw 'Enter attempted to expand the empty folder.' }
    [PushSmokeInput]::Keys($taskMain,[int[]]@(40,13))
    Wait-Rejected { (Read-RejectedLog).Contains('PROJECT directory="aab-folder" offset=0') }
    Capture-Rejected '03-project-folders.png' $taskMain
    [IO.File]::WriteAllText((Join-Path $taskRepo 'untracked-only.txt'), 'new')
    Wait-Rejected { (Read-RejectedLog).Contains('untracked-only.txt') }
    [PushSmokeInput]::Click($taskMain,150,134)
    Wait-Rejected { (Read-RejectedLog).Contains('UI_CHANGE cursor=Some(Group(true))') }
    [PushSmokeInput]::Keys($taskMain,[int[]]@(39,39))
    Wait-Rejected { (Read-RejectedLog).Contains('UI_CHANGE cursor=Some(File("untracked-only.txt"))') }
    Capture-Rejected '04-untracked-only.png' $taskMain
    Stop-Rejected

    $stale = [PSCustomObject]@{path=$taskRepo+'-missing'; name='Missing project'; branch='master'}
    ConvertTo-Json -InputObject (@($stale) + $projects) | Set-Content -LiteralPath $recent -Encoding utf8
    Start-Rejected 'stale-project' -WithoutProject
    Wait-Rejected { (Read-RejectedLog).Contains("first_id=$head") }
    Wait-Rejected { (Find-Rejected $projectTitle) -eq $taskMain }
    Stop-Rejected

    ConvertTo-Json -InputObject @($stale) | Set-Content -LiteralPath $recent -Encoding utf8
    Start-Rejected 'missing-project' -WithoutProject
    Wait-Rejected { (Read-RejectedLog).Contains('STARTUP welcome') }
    if ((Find-Rejected 'GhostyGit') -ne $taskMain) { throw 'The empty window kept the title of a missing project.' }
    [ordered]@{result='passed'; fixture=$taskRepo; first_start=$true; restores_project=$true; skips_missing=$true; all_missing_welcome=$true; empty_folder_is_leaf=$true; untracked_only_at_first_row=$true; window_title=$true} |
        ConvertTo-Json | Tee-Object -FilePath $taskResult
} catch {
    if ($taskProcess -and -not $taskProcess.HasExited) { Capture-Rejected 'failure.png' $taskMain }
    [ordered]@{result='failed';fixture=$taskRepo;error=$_.Exception.Message} | ConvertTo-Json | Set-Content -LiteralPath $taskResult
    throw
} finally {
    Stop-Rejected
}
