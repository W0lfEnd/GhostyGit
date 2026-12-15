$ErrorActionPreference='Stop'
$taskRoot=Split-Path -Parent $PSScriptRoot
$taskFixture=Join-Path $taskRoot ('.references\log-filter-'+[guid]::NewGuid().ToString('N'))
$taskArtifacts=Join-Path $taskRoot 'artifacts\log-filter-smoke'
[IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
$taskResult=Join-Path $taskArtifacts 'result.json'
[ordered]@{result='running'; fixture=$taskFixture} | ConvertTo-Json | Set-Content -LiteralPath $taskResult
$taskMenu=(& python (Join-Path $PSScriptRoot 'create-menu-fixture.py') $taskFixture --all-refs) | ConvertFrom-Json
if($LASTEXITCODE -ne 0){throw 'Cannot create the isolated log fixture.'}
$taskRepo=$taskMenu.repo
$taskData=$taskMenu.data
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')
$taskBlocked=Test-RejectedGit $taskRepo @('rev-parse','blocked')
$null=Test-RejectedGit $taskRepo @('checkout','-b','topic.1')
$null=Test-RejectedGit $taskRepo @('commit','--allow-empty','-m','Fix axc')
$taskTopic=Test-RejectedGit $taskRepo @('rev-parse','HEAD')
$null=Test-RejectedGit $taskRepo @('checkout','main')
$null=Test-RejectedGit $taskRepo @('commit','--allow-empty','-m',"fix abc`n`nBODY needle")
$taskLower=Test-RejectedGit $taskRepo @('rev-parse','HEAD')
$null=Test-RejectedGit $taskRepo @('commit','--allow-empty','-m','literal [ marker')
$taskLiteral=Test-RejectedGit $taskRepo @('rev-parse','HEAD')
$taskHead=Test-RejectedGit $taskRepo @('rev-parse','HEAD')
$taskIndex=[Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index')))
$taskWork=[IO.File]::ReadAllText((Join-Path $taskRepo 'src/main.rs'))
function Log-Ids([string[]]$Revisions) {return @( (Test-RejectedGit $taskRepo (@('rev-list')+$Revisions)) -split "`n" | Where-Object {$_})}
$taskAll=Log-Ids @('--all','HEAD')
$taskMainIds=Log-Ids @('HEAD')
$taskBlockedIds=Log-Ids @('blocked')
function Last-Filter {
    $matches=[regex]::Matches((Read-RejectedLog),'LOG_FILTER text=(.*?) regex=(true|false) case=(true|false) branches=(\[.*?\]) commits=(\[.*?\])')
    if(-not $matches.Count){return $null}
    $entry=$matches[$matches.Count-1]
    return @{text=($entry.Groups[1].Value | ConvertFrom-Json); regex=($entry.Groups[2].Value -eq 'true'); case=($entry.Groups[3].Value -eq 'true'); branches=@($entry.Groups[4].Value | ConvertFrom-Json); ids=@($entry.Groups[5].Value | ConvertFrom-Json)}
}
function Await-Filter([string]$Text,[string[]]$Ids,[bool]$Regex=$false,[bool]$Case=$false,[string[]]$Branches=@()) {
    Wait-Rejected {
        $entry=Last-Filter
        $entry -and $entry.text -ceq $Text -and $entry.regex -eq $Regex -and $entry.case -eq $Case -and
        (@($entry.ids | Sort-Object) -join ',') -eq (@($Ids | Sort-Object) -join ',') -and
        (@($entry.branches | Sort-Object) -join ',') -ceq (@($Branches | Sort-Object) -join ',')
    }
}
function Search-Log([string]$Text) {
    [PushSmokeInput]::Click($taskMain,450,102)
    Start-Sleep -Milliseconds 180
    [PushSmokeInput]::Key($taskMain,65,$false,$true)
    [PushSmokeInput]::Type($taskMain,$Text)
    if(-not $Text){[PushSmokeInput]::Keys($taskMain,[int[]]@(8))}
}
function Open-BranchFilter {
    [PushSmokeInput]::Click($taskMain,640,102)
    Start-Sleep -Milliseconds 250
}
function Select-Branch([string]$Name, [switch]$Complete) {
    Open-BranchFilter
    [PushSmokeInput]::Type($taskMain,$Name)
    Start-Sleep -Milliseconds 180
    if ($Complete) {
        [PushSmokeInput]::Keys($taskMain,[int[]]@(9))
        Capture-Rejected '12-branch-completion.png' $taskMain
    }
    [PushSmokeInput]::Keys($taskMain,[int[]]@(13))
}
function Select-AllBranches {Open-BranchFilter; [PushSmokeInput]::Keys($taskMain,[int[]]@(13))}
function Open-Values {Open-BranchFilter; [PushSmokeInput]::Keys($taskMain,[int[]]@(40,13)); Start-Sleep -Milliseconds 180}
function Fill-Values([string]$Values) {
    [PushSmokeInput]::Key($taskMain,65,$false,$true)
    [PushSmokeInput]::Type($taskMain,$Values)
}
function Toggle-TextOption([bool]$Case) {
    [PushSmokeInput]::Click($taskMain,592,102)
    Start-Sleep -Milliseconds 180
    if($Case){[PushSmokeInput]::Keys($taskMain,[int[]]@(40))}
    [PushSmokeInput]::Keys($taskMain,[int[]]@(13))
}
try {
    Start-Rejected 'log-filter'
    Search-Log '^fix a.c'
    Await-Filter '^fix a.c' @()
    Capture-Rejected '01-no-literal-matches.png' $taskMain
    Toggle-TextOption $false
    Await-Filter '^fix a.c' @($taskTopic,$taskLower) $true
    Capture-Rejected '02-regex-matches.png' $taskMain
    Search-Log '^fix a.c'
    Await-Filter '^fix a.c' @($taskTopic,$taskLower) $true
    Toggle-TextOption $true
    Await-Filter '^fix a.c' @($taskLower) $true $true
    Capture-Rejected '03-match-case.png' $taskMain
    Search-Log '['
    Await-Filter '[' @($taskLiteral) $true $true
    Capture-Rejected '04-invalid-regex-literal.png' $taskMain
    Search-Log ''
    Await-Filter '' $taskAll $true $true
    Toggle-TextOption $false
    Await-Filter '' $taskAll $false $true
    Toggle-TextOption $true
    Await-Filter '' $taskAll

    Select-Branch 'blo'
    Await-Filter '' $taskBlockedIds $false $false @('blocked')
    Capture-Rejected '05-blocked-branch.png' $taskMain
    Search-Log 'BODY'
    Await-Filter 'BODY' @() $false $false @('blocked')
    Search-Log ''
    Await-Filter '' $taskBlockedIds $false $false @('blocked')
    Select-Branch 'hea' -Complete
    Await-Filter '' $taskMainIds $false $false @('HEAD')
    Capture-Rejected '06-head-filter.png' $taskMain
    Search-Log ($taskBlocked.Substring(0,10)+', '+$taskTopic.Substring(0,10))
    Await-Filter ($taskBlocked.Substring(0,10)+', '+$taskTopic.Substring(0,10)) @($taskBlocked,$taskTopic) $false $false @('HEAD')
    Capture-Rejected '07-multiple-hashes.png' $taskMain
    Search-Log ''
    Await-Filter '' $taskMainIds $false $false @('HEAD')

    Open-Values
    Fill-Values 'missing'
    [PushSmokeInput]::Keys($taskMain,[int[]]@(27))
    Await-Filter '' $taskMainIds $false $false @('HEAD')
    Open-Values
    Fill-Values 'main|topic.*|-blo'
    Capture-Rejected '08-select-values.png' $taskMain
    [PushSmokeInput]::Keys($taskMain,[int[]]@(9))
    [PushSmokeInput]::Key($taskMain,13,$false,$true)
    $taskUnion=Log-Ids @('main','topic.1')
    Await-Filter '' $taskUnion $false $false @('main','topic.*','-blocked')
    Capture-Rejected '09-multiple-branches.png' $taskMain
    Select-AllBranches
    Await-Filter '' $taskAll
    [PushSmokeInput]::Click($taskMain,640,102)
    Start-Sleep -Milliseconds 200
    Capture-Rejected '10-branch-popup.png' $taskMain
    [PushSmokeInput]::Keys($taskMain,[int[]]@(27))
    Select-Branch 'blocked'
    Await-Filter '' $taskBlockedIds $false $false @('blocked')
    $taskNext=Test-RejectedGit $taskRepo @('commit-tree','HEAD^{tree}','-p','blocked','-m','External branch commit')
    $null=Test-RejectedGit $taskRepo @('update-ref','refs/heads/blocked',$taskNext,$taskBlocked)
    Wait-Rejected {(Read-RejectedLog).Contains("first_id=$taskNext")}
    Capture-Rejected '11-filter-after-external-update.png' $taskMain
    if((Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $taskHead -or [Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index'))) -ne $taskIndex -or [IO.File]::ReadAllText((Join-Path $taskRepo 'src/main.rs')) -cne $taskWork){throw 'Log filtering changed local data.'}
    Start-Sleep -Milliseconds 700
    $taskQuiet=(Get-Item -LiteralPath $taskLog).Length
    Start-Sleep -Milliseconds 1800
    if((Get-Item -LiteralPath $taskLog).Length -ne $taskQuiet){throw 'The idle log kept reading history.'}
    $taskProcess.Refresh()
    [ordered]@{result='passed'; fixture=$taskFixture; literal_regex_case=$true; invalid_regex_falls_back=$true; branch_reachability=$true; branch_text_intersection=$true; hashes_override_branches=$true; multiple_patterns_exclusions=$true; cancel_preserves_filter=$true; external_update_preserves_filter=$true; local_data_unchanged=$true; idle_quiet=$true; working_set_mib=[math]::Round($taskProcess.WorkingSet64/1MB,2); private_memory_mib=[math]::Round($taskProcess.PrivateMemorySize64/1MB,2)} | ConvertTo-Json | Tee-Object -FilePath $taskResult
} catch {
    [ordered]@{result='failed'; fixture=$taskFixture; error=$_.Exception.Message; stack=$_.ScriptStackTrace} | ConvertTo-Json | Set-Content -LiteralPath $taskResult
    throw
} finally {Stop-Rejected}
