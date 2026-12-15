$ErrorActionPreference = 'Stop'
$taskRoot = Split-Path -Parent $PSScriptRoot
$taskFixture = Join-Path $taskRoot ('.references\commit-draft-' + [guid]::NewGuid().ToString('N'))
$taskArtifacts = Join-Path $taskRoot 'artifacts\commit-draft-smoke'
[System.IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
$taskMenu = (& python (Join-Path $PSScriptRoot 'create-menu-fixture.py') $taskFixture) | ConvertFrom-Json
if ($LASTEXITCODE -ne 0) { throw 'Cannot create the commit draft fixture.' }
$taskRepo = $taskMenu.repo
$taskData = $taskMenu.data
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')
function Read-CommitDrafts {
    Get-ChildItem -LiteralPath (Join-Path $taskData 'projects') -Filter '*.commit.json' -File -ErrorAction SilentlyContinue | ForEach-Object {
        $stream = [System.IO.FileStream]::new($_.FullName,[System.IO.FileMode]::Open,[System.IO.FileAccess]::Read,([System.IO.FileShare]::ReadWrite -bor [System.IO.FileShare]::Delete))
        $reader = [System.IO.StreamReader]::new($stream)
        try { $reader.ReadToEnd() | ConvertFrom-Json } finally { $reader.Dispose() }
    }
}
function Set-CommitDraft([string] $Text) {
    [PushSmokeInput]::Key($taskMain,75,$false,$true)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Key($taskMain,65,$false,$true)
    $lines=$Text.Split("`n")
    for($i=0;$i -lt $lines.Length;$i++) {
        if($i -gt 0){[PushSmokeInput]::Key($taskMain,13)}
        [PushSmokeInput]::Type($taskMain,$lines[$i])
    }
}
function Read-CommitMessage([string] $Repository) {
    return (Test-RejectedGit $Repository @('log','-1','--format=%B')).TrimEnd([char[]]"`r`n")
}
function Switch-RecentDraftProject([string] $Name) {
    [PushSmokeInput]::Click($taskMain,150,20)
    Start-Sleep -Milliseconds 150
    [PushSmokeInput]::Key($taskMain,40)
    [PushSmokeInput]::Key($taskMain,13)
    Wait-Rejected {
        $states=[regex]::Matches((Read-RejectedLog),'NAVIGATION branches=\d+ recent=\["([^\"]*)"')
        $states.Count -gt 0 -and $states[-1].Groups[1].Value.EndsWith('/'+$Name)
    }
    Start-Sleep -Milliseconds 150
}
$taskFirst = "Зміна першого проєкту`n`nДеталі 🦀"
$taskSecond = "Другий проєкт`n`nОкреме повідомлення"
$taskFollowing = 'Follow-up typed during commit'
$taskLatest = 'Latest text just before closing'
$taskHookRelease = Join-Path $taskMenu.other '.git\draft-hook-release'
[System.IO.File]::WriteAllText((Join-Path $taskMenu.other 'README.md'),"Second project changes`n")
try {
    Start-Rejected 'commit-draft'
    Set-CommitDraft $taskFirst
    Switch-RecentDraftProject 'visual-fixture'
    Set-CommitDraft $taskSecond
    Wait-Rejected { @((Read-CommitDrafts) | Where-Object message -eq $taskSecond).Count -eq 1 }
    Switch-RecentDraftProject 'push-fixture'
    Capture-Rejected '01-restored-first-project.png' $taskMain
    $taskCount = [int](Test-RejectedGit $taskMenu.repo @('rev-list','--count','HEAD'))
    [PushSmokeInput]::Click($taskMain,90,865)
    Wait-Rejected { (Read-CommitMessage $taskMenu.repo) -eq $taskFirst }
    if ([int](Test-RejectedGit $taskMenu.repo @('rev-list','--count','HEAD')) -ne $taskCount+1) { throw 'The restored draft amended an existing commit.' }
    Wait-Rejected { @((Read-CommitDrafts) | Where-Object message -eq '').Count -eq 1 }
    Stop-Rejected
    Start-Rejected 'draft-restart'
    Switch-RecentDraftProject 'visual-fixture'
    Capture-Rejected '02-restored-second-after-restart.png' $taskMain
    [PushSmokeInput]::Click($taskMain,90,865)
    Wait-Rejected { (Read-CommitMessage $taskMenu.other) -eq $taskSecond }
    Wait-Rejected { (Read-RejectedLog).Contains('STATE kind=Snapshot branch="master" changes=[]') }
    [System.IO.File]::WriteAllText((Join-Path $taskMenu.other '.git\hooks\pre-commit'),"#!/bin/sh`nprintf started > .git/draft-hook-started`nwhile test ! -f .git/draft-hook-release; do sleep 0.05; done`n")
    [System.IO.File]::WriteAllText((Join-Path $taskMenu.other 'README.md'),"Slow commit changes`n")
    Wait-Rejected { (Read-RejectedLog).Contains('STATE kind=Status branch="master" changes=["README.md"]') }
    [PushSmokeInput]::Click($taskMain,84,134)
    Set-CommitDraft 'Slow commit message'
    [PushSmokeInput]::Click($taskMain,90,865)
    Wait-Rejected { Test-Path -LiteralPath (Join-Path $taskMenu.other '.git\draft-hook-started') }
    Set-CommitDraft $taskFollowing
    [System.IO.File]::WriteAllText($taskHookRelease,'release')
    Wait-Rejected { (Read-CommitMessage $taskMenu.other) -eq 'Slow commit message' }
    Wait-Rejected { @((Read-CommitDrafts) | Where-Object message -eq $taskFollowing).Count -eq 1 }
    Capture-Rejected '03-follow-up-preserved.png' $taskMain
    Set-CommitDraft $taskLatest
    Stop-Rejected
    $taskRepo=$taskMenu.other
    [System.IO.File]::WriteAllText((Join-Path $taskMenu.other 'README.md'),"After restart changes`n")
    Start-Rejected 'draft-final-close'
    Capture-Rejected '04-latest-after-close.png' $taskMain
    [PushSmokeInput]::Click($taskMain,90,865)
    Wait-Rejected { (Read-CommitMessage $taskMenu.other) -eq $taskLatest }
    Start-Sleep -Milliseconds 600
    $taskProtectedDraft = Get-ChildItem -LiteralPath (Join-Path $taskData 'projects') -Filter '*.commit.json' -File | Where-Object {
        (Get-Content -LiteralPath $_.FullName -Raw | ConvertFrom-Json).project.EndsWith('visual-fixture')
    } | Select-Object -First 1
    if (-not $taskProtectedDraft) { throw 'The active project draft file is missing.' }
    $taskOriginalAttributes = [System.IO.File]::GetAttributes($taskProtectedDraft.FullName)
    $taskSavedBytes = [System.IO.File]::ReadAllText($taskProtectedDraft.FullName)
    [System.IO.File]::SetAttributes($taskProtectedDraft.FullName,($taskOriginalAttributes -bor [System.IO.FileAttributes]::ReadOnly))
    Set-CommitDraft 'Text retained after a failed save'
    [void][PushSmokeInput]::SendMessageW($taskMain,0x10,[IntPtr]::Zero,[IntPtr]::Zero)
    Start-Sleep -Milliseconds 200
    if ($taskProcess.HasExited -or -not [PushSmokeInput]::IsWindow($taskMain)) { throw 'A failed draft save closed the client and lost its text.' }
    if ([System.IO.File]::ReadAllText($taskProtectedDraft.FullName) -ne $taskSavedBytes) { throw 'The failed draft save replaced the previous file.' }
    Capture-Rejected '05-save-error-keeps-window.png' $taskMain
    [System.IO.File]::SetAttributes($taskProtectedDraft.FullName,$taskOriginalAttributes)
    Stop-Rejected
    if ((Get-Content -LiteralPath $taskProtectedDraft.FullName -Raw | ConvertFrom-Json).message -ne 'Text retained after a failed save') { throw 'The retry did not save the retained message.' }
    [ordered]@{result='passed'; fixture=$taskFixture; separate_project_messages=$true; restored_message_committed=$true; restart_preserves_draft=$true; successful_commit_clears_unchanged_draft=$true; edits_during_commit_survive=$true; closing_flushes_latest_text=$true; save_error_preserves_text=$true} | ConvertTo-Json | Set-Content (Join-Path $taskArtifacts 'result.json')
    Get-Content (Join-Path $taskArtifacts 'result.json')
} finally {
    if ($taskProtectedDraft -and (Test-Path -LiteralPath $taskProtectedDraft.FullName)) { [System.IO.File]::SetAttributes($taskProtectedDraft.FullName,$taskOriginalAttributes) }
    if (Test-Path -LiteralPath (Split-Path -Parent $taskHookRelease)) { [System.IO.File]::WriteAllText($taskHookRelease,'release') }
    Stop-Rejected
}
