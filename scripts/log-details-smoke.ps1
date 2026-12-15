$ErrorActionPreference='Stop'
$taskRoot=Split-Path -Parent $PSScriptRoot
$taskFixture=Join-Path $taskRoot ('.references\log-details-'+[guid]::NewGuid().ToString('N'))
$taskArtifacts=Join-Path $taskRoot 'artifacts\log-details-smoke'
[IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
$taskResult=Join-Path $taskArtifacts 'result.json'
[ordered]@{result='running';fixture=$taskFixture} | ConvertTo-Json | Set-Content -LiteralPath $taskResult
$taskMenu=(& python (Join-Path $PSScriptRoot 'create-menu-fixture.py') $taskFixture --all-refs) | ConvertFrom-Json
if($LASTEXITCODE -ne 0){throw 'Cannot create the isolated log details fixture.'}
$taskRepo=$taskMenu.repo;$taskData=$taskMenu.data
$taskKnown=@'
from pathlib import Path
import subprocess,sys,os,time,json
p=Path(sys.argv[1]); now=int(time.time())
def git(*args,env=None):
 return subprocess.check_output(['git','-C',str(p),*args],env=env,stderr=subprocess.PIPE,text=True,encoding='utf-8').strip()
git('restore','--source=HEAD','--staged','--worktree','--','.')
def commit(path,text,message,name,email,seconds):
 f=p/path;f.parent.mkdir(parents=True,exist_ok=True);f.write_text(text,encoding='utf-8');git('add','--',path)
 env=dict(os.environ,GIT_AUTHOR_NAME=name,GIT_AUTHOR_EMAIL=email,GIT_AUTHOR_DATE=f'{seconds} +0000',GIT_COMMITTER_DATE=f'{seconds} +0000')
 git('commit','-m',message,env=env);return git('rev-parse','HEAD')
old=commit('src/main.rs','old source\n','Old Alice source','Alice Smith','alice@example.invalid',now-10*86400)
older_doc=commit('docs/note.txt','older note\n','Older Alice docs','Alice Smith','alice@example.invalid',now-2*86400)
bob=commit('src/main.rs','bob source\n','Today Bob source','Bob','bob@example.invalid',now-3600)
today_doc=commit('docs/note.txt','today note\n','Today Alice docs','Alice Smith','alice@example.invalid',now-1800)
alias=commit('src/main.rs','alias source\n','Today alias source','alice.smith','alice@example.invalid',now-600)
git('config','user.name','Alice Smith');git('config','user.email','alice@example.invalid')
all_ids=git('rev-list','--all','HEAD').splitlines()
recent=git('rev-list','--since-as-filter=@'+str(now-86400),'--all','HEAD').splitlines()
week=git('rev-list','--since-as-filter=@'+str(now-7*86400),'--all','HEAD').splitlines()
source=git('log','--format=%H','--all','HEAD','--full-history','--simplify-merges','--','src').splitlines()
(p/'untracked-not-listed.txt').write_text('untracked',encoding='utf-8')
(p/'target').mkdir(exist_ok=True);(p/'target'/'ignored.txt').write_text('ignored',encoding='utf-8')
(p/'src/main.rs').write_text('staged source\n',encoding='utf-8');git('add','src/main.rs');(p/'src/main.rs').write_text('working source\n',encoding='utf-8')
print(json.dumps(dict(all=all_ids,alice=[old,older_doc,today_doc,alias],docs=[older_doc,today_doc],today_doc=today_doc,bob=bob,recent=recent,week=week,source=source),ensure_ascii=False))
'@ | python - $taskRepo | ConvertFrom-Json
if($LASTEXITCODE -ne 0){throw 'Cannot prepare author and date history.'}
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')
$taskHead=Test-RejectedGit $taskRepo @('rev-parse','HEAD')
$taskIndex=[Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index')))
$taskWork=[IO.File]::ReadAllText((Join-Path $taskRepo 'src/main.rs'))
function Last-Details {
 $matches=[regex]::Matches((Read-RejectedLog),'LOG_FILTER text=(.*?) regex=(true|false) case=(true|false) branches=(\[.*?\]) commits=(\[.*?\]) users=(\[.*?\]) after=(None|Some\((\d+)\)) before=(None|Some\((\d+)\)) paths=(\[.*?\])')
 if(-not $matches.Count){return $null};$entry=$matches[-1]
 return @{ids=@($entry.Groups[5].Value|ConvertFrom-Json);users=@($entry.Groups[6].Value|ConvertFrom-Json);after=$entry.Groups[8].Value;before=$entry.Groups[10].Value;paths=@($entry.Groups[11].Value|ConvertFrom-Json)}
}
function Await-Details([string[]]$Ids,[string[]]$Users=@(),[string[]]$Paths=@(),[string]$Date='none') {
 Wait-Rejected {
  $entry=Last-Details
  $dates=$entry -and $(switch($Date){'none'{-not $entry.after -and -not $entry.before};'after'{$entry.after -and -not $entry.before};'both'{$entry.after -and $entry.before}})
  $entry -and $dates -and (@($entry.ids|Sort-Object)-join ',') -eq (@($Ids|Sort-Object)-join ',') -and
  (@($entry.users|Sort-Object)-join ',') -ceq (@($Users|Sort-Object)-join ',') -and (@($entry.paths|Sort-Object)-join ',') -ceq (@($Paths|Sort-Object)-join ',')
 }
}
function Open-Filter([string]$Name) {
 $x=switch($Name){'User'{708};'Date'{765};'Paths'{823}}
 [PushSmokeInput]::Click($taskMain,$x,102);Start-Sleep -Milliseconds 250
}
function Choose-Filter([string]$Name,[int]$Index) {
 Open-Filter $Name
 for($step=0;$step -lt $Index;$step++){[PushSmokeInput]::Keys($taskMain,[int[]]@(40))}
 [PushSmokeInput]::Keys($taskMain,[int[]]@(13));Start-Sleep -Milliseconds 180
}
function Select-Values([string]$Name,[string]$Text,[bool]$Cancel=$false) {
 Choose-Filter $Name 1
 [PushSmokeInput]::Key($taskMain,65,$false,$true);[PushSmokeInput]::Type($taskMain,$Text)
 if($Cancel){[PushSmokeInput]::Keys($taskMain,[int[]]@(27))}else{[PushSmokeInput]::Key($taskMain,13,$false,$true)}
}
function User-Me {
 $reads=[regex]::Matches((Read-RejectedLog),'STATE kind=LogUsers').Count
 Open-Filter 'User';Wait-Rejected {[regex]::Matches((Read-RejectedLog),'STATE kind=LogUsers').Count -gt $reads};Start-Sleep -Milliseconds 150
 [PushSmokeInput]::Keys($taskMain,[int[]]@(40,40,13))
}
function Open-Period {
 Choose-Filter 'Date' 1
 Wait-Rejected {(Find-Rejected 'Select Period') -ne [IntPtr]::Zero}
 $script:taskPeriod=Find-Rejected 'Select Period'
 if([PushSmokeInput]::IsWindowEnabled($taskMain) -or [PushSmokeInput]::GetWindow($taskPeriod,4) -ne $taskMain){throw 'Select Period has the wrong owner.'}
 Start-Sleep -Milliseconds 200
}
function Closed-Period {Wait-Rejected {(Find-Rejected 'Select Period') -eq [IntPtr]::Zero -and [PushSmokeInput]::IsWindowEnabled($taskMain)}}
function Open-PathsTree {
 $reads=[regex]::Matches((Read-RejectedLog),'LOG_PATHS path=""').Count
 Choose-Filter 'Paths' 2
 Wait-Rejected {(Find-Rejected 'Select Paths to Filter by') -ne [IntPtr]::Zero}
 $script:taskPaths=Find-Rejected 'Select Paths to Filter by'
 if([PushSmokeInput]::IsWindowEnabled($taskMain) -or [PushSmokeInput]::GetWindow($taskPaths,4) -ne $taskMain){throw 'The path chooser has the wrong owner.'}
 Wait-Rejected {[regex]::Matches((Read-RejectedLog),'LOG_PATHS path=""').Count -gt $reads};Start-Sleep -Milliseconds 300
}
function Search-Details([string]$Text) {
 [PushSmokeInput]::Click($taskMain,450,102);Start-Sleep -Milliseconds 150
 [PushSmokeInput]::Key($taskMain,65,$false,$true);[PushSmokeInput]::Type($taskMain,$Text)
 if(-not $Text){[PushSmokeInput]::Keys($taskMain,[int[]]@(8))}
}
try {
 Start-Rejected 'log-details'
 User-Me;Await-Details $taskKnown.alice @('*');Capture-Rejected '01-me.png' $taskMain
 Choose-Filter 'User' 0;Await-Details $taskKnown.all
 Open-Filter 'User';[PushSmokeInput]::Type($taskMain,'bob');Start-Sleep -Milliseconds 180
 [PushSmokeInput]::Keys($taskMain,[int[]]@(40,40,13));Await-Details @($taskKnown.bob) @('Bob');Capture-Rejected '02-author-search.png' $taskMain
 Choose-Filter 'User' 0;Await-Details $taskKnown.all
 Select-Values 'User' 'Alice Smith|Bob';Await-Details (@($taskKnown.alice)+@($taskKnown.bob)) @('Alice Smith','Bob')
 Select-Values 'User' 'missing' $true;Await-Details (@($taskKnown.alice)+@($taskKnown.bob)) @('Alice Smith','Bob')
 Choose-Filter 'User' 0;Await-Details $taskKnown.all

 Select-Values 'Paths' 'docs';Await-Details $taskKnown.docs @() @('docs');Capture-Rejected '03-path-text.png' $taskMain
 Select-Values 'Paths' 'src' $true;Await-Details $taskKnown.docs @() @('docs')
 Open-PathsTree
 [PushSmokeInput]::Keys($taskPaths,[int[]]@(40,32,13));Start-Sleep -Milliseconds 150
 if((Find-Rejected 'Select Paths to Filter by') -eq [IntPtr]::Zero){throw 'An empty tree selection enabled OK.'}
 [PushSmokeInput]::Keys($taskPaths,[int[]]@(32,39));Start-Sleep -Milliseconds 350
 [PushSmokeInput]::Keys($taskPaths,[int[]]@(40,32));Capture-Rejected '04-folder-selection.png' $taskPaths
 [PushSmokeInput]::Keys($taskPaths,[int[]]@(9,13))
 Wait-Rejected {(Find-Rejected 'Select Paths to Filter by') -eq [IntPtr]::Zero};Await-Details $taskKnown.docs @() @('docs')
 Open-PathsTree;[PushSmokeInput]::Keys($taskPaths,[int[]]@(40,32,40,32));Capture-Rejected '05-tree-cancel.png' $taskPaths
 [PushSmokeInput]::Keys($taskPaths,[int[]]@(27));Wait-Rejected {[PushSmokeInput]::IsWindowEnabled($taskMain)};Await-Details $taskKnown.docs @() @('docs')

 Open-Period
 [PushSmokeInput]::Keys($taskPeriod,[int[]]@(32,9));[PushSmokeInput]::Key($taskPeriod,65,$false,$true);[PushSmokeInput]::Type($taskPeriod,'not a date')
 [PushSmokeInput]::Key($taskPeriod,13,$false,$true);Start-Sleep -Milliseconds 150
 if((Find-Rejected 'Select Period') -eq [IntPtr]::Zero){throw 'The period dialog accepted an invalid date.'}
 Capture-Rejected '06-invalid-date.png' $taskPeriod
 [PushSmokeInput]::Keys($taskPeriod,[int[]]@(27));Closed-Period;Await-Details $taskKnown.docs @() @('docs')
 Open-Period
 [PushSmokeInput]::Keys($taskPeriod,[int[]]@(32,9));[PushSmokeInput]::Key($taskPeriod,65,$false,$true);[PushSmokeInput]::Type($taskPeriod,'31/01/2020')
 [PushSmokeInput]::Keys($taskPeriod,[int[]]@(9,32))
 Wait-Rejected {(Find-Rejected '') -ne [IntPtr]::Zero}
 $taskCalendar=Find-Rejected ''
 if([PushSmokeInput]::GetWindow($taskCalendar,4) -ne $taskPeriod){throw 'The calendar has the wrong owner.'}
 Capture-Rejected '07-calendar.png' $taskCalendar
 [PushSmokeInput]::Keys($taskCalendar,[int[]]@(34,33,34,39,13))
 Wait-Rejected {(Find-Rejected '') -eq [IntPtr]::Zero};Start-Sleep -Milliseconds 180
 [PushSmokeInput]::Click($taskPeriod,343,70);Start-Sleep -Milliseconds 180
 [PushSmokeInput]::Click($taskPeriod,450,70);Start-Sleep -Milliseconds 180
 [PushSmokeInput]::Key($taskPeriod,65,$false,$true);[PushSmokeInput]::Type($taskPeriod,'31/12/2030')
 Capture-Rejected '08-custom-period.png' $taskPeriod
 [PushSmokeInput]::Key($taskPeriod,13,$false,$true);Closed-Period;Await-Details $taskKnown.docs @() @('docs') 'both'
 $taskExpectedAfter=[DateTimeOffset]::new([datetime]::new(2020,3,1,0,0,0,[DateTimeKind]::Local)).ToUnixTimeSeconds()
 if([long](Last-Details).after -ne $taskExpectedAfter){throw 'The calendar did not preserve the month boundary and leap day.'}
 User-Me;Await-Details $taskKnown.docs @('*') @('docs') 'both'
 Search-Details 'Today';Await-Details @($taskKnown.today_doc) @('*') @('docs') 'both'
 Search-Details $taskKnown.bob.Substring(0,12);Await-Details @($taskKnown.bob) @('*') @('docs') 'both'
 Search-Details '';Await-Details $taskKnown.docs @('*') @('docs') 'both'
 Choose-Filter 'User' 0;Await-Details $taskKnown.docs @() @('docs') 'both'
 Choose-Filter 'Date' 0;Await-Details $taskKnown.docs @() @('docs')
 Choose-Filter 'Paths' 0;Await-Details $taskKnown.all

 Choose-Filter 'Date' 2;Await-Details $taskKnown.recent @() @() 'after';Capture-Rejected '09-last-day.png' $taskMain
 Choose-Filter 'Date' 0;Await-Details $taskKnown.all
 Choose-Filter 'Date' 3;Await-Details $taskKnown.week @() @() 'after';Capture-Rejected '10-last-week.png' $taskMain
 Choose-Filter 'Date' 0;Await-Details $taskKnown.all
 Open-PathsTree;[PushSmokeInput]::Keys($taskPaths,[int[]]@(40,40,32,13))
 Wait-Rejected {(Find-Rejected 'Select Paths to Filter by') -eq [IntPtr]::Zero};Await-Details $taskKnown.source @() @('src');Capture-Rejected '11-tree-applied.png' $taskMain
 if((Read-RejectedLog) -match 'LOG_PATHS[^\r\n]*(untracked-not-listed|target[/\\]ignored)'){throw 'The chooser listed unversioned or ignored files.'}
 if((Test-RejectedGit $taskRepo @('rev-parse','HEAD')) -ne $taskHead -or [Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $taskRepo '.git/index'))) -ne $taskIndex -or [IO.File]::ReadAllText((Join-Path $taskRepo 'src/main.rs')) -cne $taskWork){throw 'The log details filters changed local data.'}
 Start-Sleep -Milliseconds 700;$taskQuiet=(Get-Item -LiteralPath $taskLog).Length;Start-Sleep -Milliseconds 1800
 if((Get-Item -LiteralPath $taskLog).Length -ne $taskQuiet){throw 'The idle application kept reading history.'}
 $taskProcess.Refresh()
 [ordered]@{result='passed';fixture=$taskFixture;me_aliases=$true;author_search_and_multiple=$true;paths_text_and_tree=$true;folder_covers_children=$true;cancel_preserves_filters=$true;invalid_date_keeps_dialog=$true;calendar_keyboard=$true;custom_period=$true;last_day_and_week=$true;combined_filters=$true;hashes_override_all=$true;local_data_unchanged=$true;idle_quiet=$true;working_set_mib=[math]::Round($taskProcess.WorkingSet64/1MB,2);private_memory_mib=[math]::Round($taskProcess.PrivateMemorySize64/1MB,2)}|ConvertTo-Json|Tee-Object -FilePath $taskResult
} catch {
 [ordered]@{result='failed';fixture=$taskFixture;error=$_.Exception.Message;stack=$_.ScriptStackTrace}|ConvertTo-Json|Set-Content -LiteralPath $taskResult;throw
} finally {Stop-Rejected}
