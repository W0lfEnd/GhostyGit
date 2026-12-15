$ErrorActionPreference='Stop'
$taskRoot=Split-Path -Parent $PSScriptRoot
$taskFixture=Join-Path $taskRoot ('.references\log-sort-'+[guid]::NewGuid().ToString('N'))
$taskArtifacts=Join-Path $taskRoot 'artifacts\log-sort-smoke'
[IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
$taskResult=Join-Path $taskArtifacts 'result.json'
[ordered]@{result='running';fixture=$taskFixture} | ConvertTo-Json | Set-Content -LiteralPath $taskResult
$taskKnown=@'
from pathlib import Path
import subprocess,sys,os,json
p=Path(sys.argv[1])/'push-fixture';p.mkdir(parents=True)
def git(*args,input=None,env=None):
 return subprocess.check_output(['git','-C',str(p),*args],input=input,env=env,stderr=subprocess.PIPE,text=True,encoding='utf-8').strip()
git('init','-b','main');git('config','user.name','Sort Author');git('config','user.email','sort@example.invalid');git('config','commit.gpgsign','false')
(p/'main.rs').write_text('fn main() {}\n',encoding='utf-8');git('add','main.rs');tree=git('write-tree')
parents=[[1,2],[3],[4],[5],[5],[]];ids=['']*6
for n in reversed(range(6)):
 stamp=f'{1700000000+(6-n)*100} +0000';env=dict(os.environ,GIT_AUTHOR_DATE=stamp,GIT_COMMITTER_DATE=stamp)
 args=['commit-tree',tree,'-m',f'keep node {n}']
 for parent in parents[n]:args+=['-p',ids[parent]]
 ids[n]=git(*args,env=env)
git('update-ref','refs/heads/main',ids[0]);git('reset','--hard','HEAD')
(p/'main.rs').write_text('fn main() { println!("staged"); }\n',encoding='utf-8');git('add','main.rs')
(p/'main.rs').write_text('fn main() { println!("working"); }\n',encoding='utf-8')
(p/'untracked.txt').write_text('local\n',encoding='utf-8')
print(json.dumps(dict(repo=str(p),data=str(p.parent/'data'),ids=ids)))
'@ | python - $taskFixture | ConvertFrom-Json
if($LASTEXITCODE -ne 0){throw 'Cannot create the isolated sorting fixture.'}
$taskRepo=$taskKnown.repo;$taskData=$taskKnown.data;$taskIds=@($taskKnown.ids)
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')
$taskHead=Test-RejectedGit $taskRepo @('rev-parse','HEAD')
$taskIndex=[Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index')))
$taskWork=[IO.File]::ReadAllText((Join-Path $taskRepo 'main.rs'))
$taskUntracked=[Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo 'untracked.txt')))
function Last-Sort {
    $matches=[regex]::Matches((Read-RejectedLog),'LOG_FILTER text=(.*?) regex=.*? commits=(\[.*?\]).*? graph=(Date|Bek|FirstParent) no_merges=(true|false)')
    if(-not $matches.Count){return $null}
    $entry=$matches[$matches.Count-1]
    return @{text=($entry.Groups[1].Value | ConvertFrom-Json);ids=@($entry.Groups[2].Value | ConvertFrom-Json);graph=$entry.Groups[3].Value;no_merges=$entry.Groups[4].Value -eq 'true'}
}
function Await-Sort([string]$Graph,[bool]$NoMerges,[int[]]$Nodes,[string]$Text='') {
    $expected=@($Nodes | ForEach-Object {$taskIds[$_]}) -join ','
    Wait-Rejected {$entry=Last-Sort; $entry -and $entry.graph -eq $Graph -and $entry.no_merges -eq $NoMerges -and $entry.text -ceq $Text -and (@($entry.ids) -join ',') -eq $expected}
    # LOG_FILTER precedes the GPUI frame that removes the previous popup.
    Start-Sleep -Milliseconds 100
}
function Open-Graph {
    [PushSmokeInput]::Click($taskMain,1143,102)
    Start-Sleep -Milliseconds 250
}
function Search-Sort([string]$Text) {
    [PushSmokeInput]::Click($taskMain,450,102)
    Start-Sleep -Milliseconds 180
    [PushSmokeInput]::Key($taskMain,65,$false,$true)
    Start-Sleep -Milliseconds 100
    [PushSmokeInput]::Type($taskMain,$Text)
    if(-not $Text){[PushSmokeInput]::Keys($taskMain,[int[]]@(8))}
}
try {
    Start-Rejected 'log-sort'
    Open-Graph
    Capture-Rejected '01-graph-options.png' $taskMain
    [PushSmokeInput]::Keys($taskMain,[int[]]@(40,13))
    Await-Sort 'Bek' $false @(0,2,4,1,3,5)
    Capture-Rejected '02-bek.png' $taskMain
    Open-Graph
    [PushSmokeInput]::Keys($taskMain,[int[]]@(35,13))
    Await-Sort 'Bek' $true @(2,4,1,3,5)
    Capture-Rejected '03-no-merges.png' $taskMain
    Search-Sort 'node 1'
    Await-Sort 'Bek' $true @(1) 'node 1'
    Search-Sort ''
    Await-Sort 'Bek' $true @(2,4,1,3,5)
    Open-Graph
    [PushSmokeInput]::Keys($taskMain,[int[]]@(40,40,13))
    Await-Sort 'FirstParent' $true @(1,3,5)
    Capture-Rejected '04-first-parent.png' $taskMain
    Open-Graph
    [PushSmokeInput]::Keys($taskMain,[int[]]@(35,13))
    Await-Sort 'FirstParent' $false @(0,1,3,5)
    Open-Graph
    [PushSmokeInput]::Keys($taskMain,[int[]]@(40,40,13))
    Await-Sort 'Date' $false @(0,1,2,3,4,5)
    Capture-Rejected '05-default.png' $taskMain
    Open-Graph
    [PushSmokeInput]::Keys($taskMain,[int[]]@(40,13))
    Await-Sort 'Bek' $false @(0,2,4,1,3,5)
    $before=[regex]::Matches((Read-RejectedLog),'LOG_FILTER ').Count
    Open-Graph
    [PushSmokeInput]::Keys($taskMain,[int[]]@(35,27))
    Start-Sleep -Milliseconds 400
    if([regex]::Matches((Read-RejectedLog),'LOG_FILTER ').Count -ne $before){throw 'Escape changed graph options.'}
    Open-Graph
    [PushSmokeInput]::Keys($taskMain,[int[]]@(35,13))
    Await-Sort 'Bek' $true @(2,4,1,3,5)
    Search-Sort 'no matching commits'
    Await-Sort 'Bek' $true @() 'no matching commits'
    [PushSmokeInput]::Click($taskMain,790,519)
    Await-Sort 'Bek' $false @(0,2,4,1,3,5)
    Capture-Rejected '06-reset-keeps-sort.png' $taskMain
    if((Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $taskHead -or [Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index'))) -ne $taskIndex -or [IO.File]::ReadAllText((Join-Path $taskRepo 'main.rs')) -cne $taskWork -or [Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo 'untracked.txt'))) -cne $taskUntracked){throw 'Sorting changed local data.'}
    Start-Sleep -Seconds 2
    $quiet=(Read-RejectedLog).Length
    Start-Sleep -Seconds 5
    if((Read-RejectedLog).Length -ne $quiet){throw 'The idle sorting client still reads history.'}
    $taskProcess.Refresh()
    [ordered]@{result='passed';fixture=$taskFixture;working_set_mib=[math]::Round($taskProcess.WorkingSet64/1MB,2);private_mib=[math]::Round($taskProcess.PrivateMemorySize64/1MB,2);checks=@('reference Bek order','No Merges','text intersection','First Parent','default after toggle','heading navigation','Escape','Reset filters keeps sort and clears parent filter','HEAD/index/staged/work/untracked preserved','idle quiet')} | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath $taskResult
} catch {
    [ordered]@{result='failed';fixture=$taskFixture;error=$_.Exception.Message} | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath $taskResult
    throw
} finally {Stop-Rejected}
