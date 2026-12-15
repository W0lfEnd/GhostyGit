param(
    [Parameter(Mandatory=$true)][int]$ProcessId,
    [ValidateSet('inventory','welcome','popup-commit','open-commit-message','close-commit-message','save-lifecycle','range-marker-oracle','syntax-rust-oracle','undo-typing-oracle','indent-oracle','caret-oracle','focused-undo-oracle','long-history-oracle','editor-mapping-oracle','navigation-oracle','diff-history-oracle','diff-history-open','diff-history-close','file-conflict-history','cancel-reference-open','preview-reference','trust-reference','close-start-failed','exit-reference','toggle-align-menu','toggle-collapse-menu','toggle-sync-menu','popup','popup-copy','popup-copy-search','popup-copy-multiple','popup-rollback','rollback','close-rollback','dismiss','file-conflict','file-conflict-scroll','file-conflict-transfer','file-conflict-eof','resize-file-conflict-diff','accept-conflict-menu','conflict-popup-all-left','conflict-popup-all-right','conflict-popup-left','conflict-popup-right','accept-first-diff','append-first-diff','scroll-diff-top','expand-conflict-fold-left','scroll-diff-right','scroll-diff-left','file-conflict-diff','close-file-conflict','file-conflict-save-memory')][string]$Mode='inventory'
)
$ErrorActionPreference='Stop'
$taskRoot=Split-Path -Parent $PSScriptRoot
$taskJbr=Join-Path $taskRoot '.references/runtime/rebased-1.1.24/jbr/bin'
$taskProcess=Get-Process -Id $ProcessId
if($taskProcess.Path -ne (Join-Path $taskRoot '.references/runtime/rebased-1.1.24/bin/rebased64.exe')){throw 'The process is not the isolated Rebased reference.'}
$taskBuild=Join-Path $taskRoot 'artifacts/reference-ui-probe'
[IO.Directory]::CreateDirectory($taskBuild) | Out-Null
$taskSource=Join-Path $PSScriptRoot 'ReferenceUiProbe.java'
$taskClass='ReferenceUiProbe'+(Get-FileHash -LiteralPath $taskSource -Algorithm SHA256).Hash.Substring(0,12)
$taskJar=Join-Path $taskBuild ($taskClass+'.jar')
if(-not (Test-Path -LiteralPath $taskJar)) {
    $taskCompiledSource=Join-Path $taskBuild ($taskClass+'.java')
    (Get-Content -LiteralPath $taskSource -Raw).Replace('public class ReferenceUiProbe {',('public class '+$taskClass+' {')) | Set-Content -LiteralPath $taskCompiledSource -Encoding utf8
    & (Join-Path $taskJbr 'javac.exe') -d $taskBuild $taskCompiledSource
    if($LASTEXITCODE -ne 0){throw 'Cannot compile the isolated reference probe.'}
    @'
from pathlib import Path
from zipfile import ZipFile, ZIP_DEFLATED
import sys
with ZipFile(sys.argv[1], 'w', compression=ZIP_DEFLATED) as archive:
    archive.writestr('META-INF/MANIFEST.MF', 'Manifest-Version: 1.0\r\nAgent-Class: '+sys.argv[3]+'\r\n\r\n')
    archive.write(Path(sys.argv[2])/(sys.argv[3]+'.class'), sys.argv[3]+'.class')
'@ | python - $taskJar $taskBuild $taskClass
    if($LASTEXITCODE -ne 0){throw 'Cannot package the isolated reference probe.'}
}
$taskOutput=Join-Path $taskBuild ($Mode+'-'+[guid]::NewGuid().ToString('N')+'.txt')
& (Join-Path $taskJbr 'java.exe') --add-modules jdk.attach -cp $taskBuild $taskClass $ProcessId $taskJar ($Mode+'|'+$taskOutput+'|'+(Join-Path $taskRoot 'tests/data/syntax-rust-cases.tsv'))
if($LASTEXITCODE -ne 0){throw 'Cannot inspect the isolated reference process.'}
$taskProbeAttempts=if($Mode -eq 'long-history-oracle'){6000}elseif($Mode -eq 'save-lifecycle'){600}else{100}
for($taskAttempt=0;$taskAttempt -lt $taskProbeAttempts;$taskAttempt++) {
    if(Test-Path -LiteralPath $taskOutput){
        if($Mode -in 'welcome','open-commit-message' -and (Test-Path -LiteralPath ($taskOutput+'.png'))){
            $taskCapture = if ($Mode -eq 'welcome') { 'artifacts/reference-welcome/welcome.png' } else { 'artifacts/reference-commit/edit-commit-message.png' }
            Copy-Item -LiteralPath ($taskOutput+'.png') -Destination (Join-Path $taskRoot $taskCapture)
        }
        Get-Content -LiteralPath $taskOutput; exit 0}
    Start-Sleep -Milliseconds 100
}
throw 'The isolated reference probe did not return its state.'
