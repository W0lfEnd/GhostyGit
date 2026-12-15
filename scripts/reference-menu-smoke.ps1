$ErrorActionPreference = 'Stop'
$taskRoot = Split-Path -Parent $PSScriptRoot
$taskFixture = Join-Path $taskRoot ('.references\reference-menu-' + [guid]::NewGuid().ToString('N'))
$taskArtifacts = Join-Path $taskRoot 'artifacts\reference-menu-smoke'
[System.IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
$taskResult = Join-Path $taskArtifacts 'result.json'
if (Test-Path -LiteralPath $taskResult) { Remove-Item -LiteralPath $taskResult }
$taskMenu = (& python (Join-Path $PSScriptRoot 'create-menu-fixture.py') $taskFixture --all-refs) | ConvertFrom-Json
if ($LASTEXITCODE -ne 0) { throw 'Cannot create the isolated reference fixture.' }
$taskRepo = $taskMenu.repo
$taskData = $taskMenu.data
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')
$null = Test-RejectedGit $taskRepo @('tag','-a','release/ї','HEAD~1','-m','Release')
$null = Test-RejectedGit $taskRepo @('branch','release/ї','HEAD')
$taskTagHead = Test-RejectedGit $taskRepo @('rev-parse','refs/tags/release/ї^{commit}')
$taskLocalHead = Test-RejectedGit $taskRepo @('rev-parse','refs/heads/release/ї')
$taskIndex = Test-RejectedGit $taskRepo @('write-tree')
$taskDirty = [System.IO.File]::ReadAllText((Join-Path $taskRepo 'src\main.rs'))
function Open-ReferenceMenu {
    [PushSmokeInput]::Click($taskMain,355,20)
    Start-Sleep -Milliseconds 200
}
function Search-Reference([string] $Query) {
    [PushSmokeInput]::Key($taskMain,65,$false,$true)
    [PushSmokeInput]::Type($taskMain,$Query)
    Start-Sleep -Milliseconds 200
}
function Read-ReferenceState([string] $Suffix) {
    $path = Get-ChildItem -LiteralPath (Join-Path $taskData 'projects') -Filter "*.$Suffix.json" -ErrorAction SilentlyContinue | Select-Object -First 1
    if (-not $path) { return $null }
    return (Get-Content -LiteralPath $path.FullName -Raw | ConvertFrom-Json)[1]
}
function Select-ReferenceTag {
    Search-Reference 'release/ї'
    [PushSmokeInput]::Key($taskMain,35,$false,$true)
    Wait-Rejected { (Read-RejectedLog) -match 'BRANCH_CURSOR Some\(Branch .*group=Some\(Tags\)' }
    [PushSmokeInput]::Key($taskMain,13)
    Start-Sleep -Milliseconds 150
}
function Toggle-ReferenceSetting([int] $Row) {
    [PushSmokeInput]::Click($taskMain,676,66)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Key($taskMain,36)
    for ($step=0; $step -lt $Row; $step++) { [PushSmokeInput]::Key($taskMain,40) }
    [PushSmokeInput]::Key($taskMain,13)
    Start-Sleep -Milliseconds 200
}
try {
    Start-Rejected 'references-initial'
    Wait-Rejected { (Read-RejectedLog).Contains('REFERENCE_MENU tags=2 recent_branches=["main", "blocked"]') }
    Open-ReferenceMenu
    Capture-Rejected '01-recent-local-remote-tags.png' $taskMain
    Select-ReferenceTag
    Capture-Rejected '02-tag-submenu.png' $taskMain
    $taskReferences = [regex]::Matches((Read-RejectedLog),'REFERENCE_MENU tags=2').Count
    $null = Test-RejectedGit $taskRepo @('tag','external/ї','HEAD')
    Wait-Rejected { (Read-RejectedLog).Contains('REFERENCE_MENU tags=3') }
    Capture-Rejected '02b-tag-submenu-after-refresh.png' $taskMain
    $null = Test-RejectedGit $taskRepo @('tag','-d','external/ї')
    Wait-Rejected { [regex]::Matches((Read-RejectedLog),'REFERENCE_MENU tags=2').Count -gt $taskReferences }
    [PushSmokeInput]::Click($taskMain,405,220)
    Wait-Rejected { (Read-ReferenceState 'favorites').overrides.'refs/tags/release/ї' -eq $true }
    if ((Read-ReferenceState 'favorites').overrides.'refs/heads/release/ї') { throw 'The tag favorite changed the same-name branch.' }
    Capture-Rejected '02c-tag-favorite.png' $taskMain
    [PushSmokeInput]::Key($taskMain,13)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Key($taskMain,13)
    Wait-Rejected { (Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -eq $taskTagHead -and (Test-RejectedGit $taskRepo @('branch','--show-current')) -eq '' }
    Wait-Rejected { (Read-RejectedLog) -match 'STATE kind=Snapshot .*branch="HEAD"' }
    if ((Read-ReferenceState 'checkout').branch -ne 'main') { throw 'Tag checkout did not preserve the previous local branch.' }
    if ((Test-RejectedGit $taskRepo @('write-tree')) -ne $taskIndex -or [System.IO.File]::ReadAllText((Join-Path $taskRepo 'src\main.rs')) -ne $taskDirty) { throw 'Tag checkout changed local content.' }
    Capture-Rejected '03-detached-tag-header.png' $taskMain
    Open-ReferenceMenu
    Select-ReferenceTag
    [PushSmokeInput]::Key($taskMain,40)
    [PushSmokeInput]::Key($taskMain,13)
    Start-Sleep -Milliseconds 200
    [PushSmokeInput]::Type($taskMain,'from-tag')
    Capture-Rejected '04-new-branch-from-tag.png' $taskMain
    [PushSmokeInput]::Key($taskMain,13)
    Wait-Rejected { (Test-RejectedGit $taskRepo @('branch','--show-current')) -eq 'from-tag' }
    if ((Test-RejectedGit $taskRepo @('rev-parse','refs/heads/from-tag')) -ne $taskTagHead) { throw 'The new branch did not start at the selected tag.' }
    Wait-Rejected { (Read-RejectedLog) -match 'STATE kind=Snapshot .*branch="from-tag"' }
    Open-ReferenceMenu
    Search-Reference 'release/ї'
    [PushSmokeInput]::Key($taskMain,36,$false,$true)
    [PushSmokeInput]::Key($taskMain,13)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Key($taskMain,13)
    Wait-Rejected { (Test-RejectedGit $taskRepo @('branch','--show-current')) -eq 'release/ї' }
    if ((Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $taskLocalHead) { throw 'Local checkout selected the same-name tag.' }
    Wait-Rejected { (Read-ReferenceState 'checkout').branch -eq 'from-tag' }
    Wait-Rejected { (Read-RejectedLog) -match 'STATE kind=Snapshot .*branch="release/ї"' }
    Open-ReferenceMenu
    Search-Reference 'blocked'
    [PushSmokeInput]::Key($taskMain,13)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Key($taskMain,13)
    Wait-Rejected { (Read-RejectedLog).Contains('FEEDBACK error=true') }
    if ((Read-ReferenceState 'checkout').branch -ne 'from-tag' -or (Test-RejectedGit $taskRepo @('branch','--show-current')) -ne 'release/ї') { throw 'Failed checkout changed the previous branch or HEAD.' }
    Open-ReferenceMenu
    Toggle-ReferenceSetting 3
    Wait-Rejected { (Read-ReferenceState 'branches').show_tags -eq $false }
    Toggle-ReferenceSetting 2
    Wait-Rejected { (Read-ReferenceState 'branches').show_recent -eq $false }
    Capture-Rejected '05-hidden-tags-and-recent.png' $taskMain
    $taskProcess.Refresh()
    $taskMemory = @{ working_set_mib = [math]::Round($taskProcess.WorkingSet64 / 1MB,2); private_mib = [math]::Round($taskProcess.PrivateMemorySize64 / 1MB,2) }
    Stop-Rejected
    $null = Test-RejectedGit $taskRepo @('reflog','expire','--expire=now','HEAD')
    Start-Rejected 'references-restored'
    Wait-Rejected { (Read-RejectedLog).Contains('REFERENCE_MENU tags=0 recent_branches=["from-tag"] previous=Some("from-tag")') }
    Open-ReferenceMenu
    Capture-Rejected '06-restored-settings.png' $taskMain
    Toggle-ReferenceSetting 2
    Wait-Rejected { (Read-ReferenceState 'branches').show_recent -eq $true }
    Capture-Rejected '07-previous-branch-without-reflog.png' $taskMain
    if ((Test-RejectedGit $taskRepo @('write-tree')) -ne $taskIndex -or [System.IO.File]::ReadAllText((Join-Path $taskRepo 'src\main.rs')) -ne $taskDirty) { throw 'Reference navigation changed local content.' }
    [ordered]@{ fixture=$taskFixture; tag_checkout=$true; tag_branch_base=$true; local_tag_name_collision=$true; tag_favorite=$true; external_refresh_keeps_submenu=$true; failed_checkout_preserves_previous=$true; settings_survive_restart=$true; previous_branch_without_reflog=$true; local_content_preserved=$true; memory=$taskMemory } | ConvertTo-Json | Set-Content -LiteralPath $taskResult
    Get-Content -LiteralPath $taskResult
} finally { Stop-Rejected }
