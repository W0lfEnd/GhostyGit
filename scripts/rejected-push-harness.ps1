function Test-RejectedGit([string] $Repository, [string[]] $Arguments) {
    $output = & git -C $Repository @Arguments
    if ($LASTEXITCODE -ne 0) { throw "The fixture Git command failed: $Arguments" }
    return ($output -join "`n")
}
function Read-RejectedLog {
    $reader = [System.IO.StreamReader]::new([System.IO.File]::Open($taskLog,[System.IO.FileMode]::Open,[System.IO.FileAccess]::Read,[System.IO.FileShare]::ReadWrite))
    try { return $reader.ReadToEnd() } finally { $reader.Dispose() }
}
function Read-RejectedText([string] $Path) {
    try {
        $stream=[IO.File]::Open($Path,[IO.FileMode]::Open,[IO.FileAccess]::Read,([IO.FileShare]::ReadWrite -bor [IO.FileShare]::Delete))
        $reader=[IO.StreamReader]::new($stream,[Text.Encoding]::UTF8,$true)
        try { return $reader.ReadToEnd() } finally { $reader.Dispose() }
    } catch [IO.IOException] {
        return $null
    }
}
function Wait-Rejected([scriptblock] $Condition) {
    for ($attempt=0; $attempt -lt 150; $attempt++) {
        if ($taskProcess.HasExited) { throw 'The client exited during the rejected push test.' }
        if (& $Condition) { return }
        Start-Sleep -Milliseconds 100
    }
    $log=Read-RejectedLog
    if ($log.Length -gt 6000) { $log=$log.Substring($log.Length-6000) }
    throw ('The native test did not reach its expected state: ' + $Condition.ToString() + '. Last log output: ' + $log)
}
function Open-RecreatedEditorFile([int] $Id, [int] $Row) {
    [PushSmokeInput]::Click($taskMain,(165+24*($Id%2)),$Row)
    $taskOpened = "EDITOR active=$Id "
    Wait-Rejected {
        if ((Read-RejectedLog).Contains($taskOpened)) { return $true }
        # F4 is unavailable while Changes still records the file as deleted.
        [PushSmokeInput]::Keys($taskMain,[int[]]@(115))
        return $false
    }
    Wait-Rejected { (Read-RejectedLog).Contains("EDITOR_REFRESH unchanged id=$Id") }
}
function Find-Rejected([string] $Title) { return [PushSmokeInput]::Find($taskProcess.Id,$Title) }
function Capture-Rejected([string] $Name, [IntPtr] $Handle) {
    Start-Sleep -Milliseconds 250
    & (Join-Path $PSScriptRoot 'capture-window.ps1') -ProcessId $taskProcess.Id -WindowHandle $Handle.ToInt64() -OutputPath (Join-Path $taskArtifacts $Name)
}
function Start-Rejected([string] $Name, [string] $Executable, [switch] $WithoutProject, [switch] $FileLog, [string] $DefaultDataAt) {
    $script:taskLog = Join-Path $taskArtifacts "$Name.log"
    $info = [System.Diagnostics.ProcessStartInfo]::new()
    $info.FileName = if($Executable){$Executable}elseif($env:RUSTGIT_NATIVE_TEST_EXECUTABLE){$env:RUSTGIT_NATIVE_TEST_EXECUTABLE}else{Join-Path $taskRoot 'target\release\ghostygit.exe'}
    if (-not $WithoutProject) { $info.ArgumentList.Add($taskRepo) }
    $info.Environment['RUSTGIT_WATCH_DIAGNOSTICS']='1'
    $info.Environment['RUSTGIT_PUSH_DIAGNOSTICS']='1'
    if ($DefaultDataAt) {
        [void]$info.Environment.Remove('RUSTGIT_DATA_DIR')
        $info.Environment['APPDATA']=$DefaultDataAt
    } else {
        $info.Environment['RUSTGIT_DATA_DIR']=$taskData
    }
    $info.UseShellExecute=$false
    $info.RedirectStandardError=-not $FileLog
    $script:taskStream=$null
    $script:taskCopy=$null
    if ($FileLog) {
        [IO.File]::WriteAllText($taskLog,'')
        $info.Environment['RUSTGIT_DIAGNOSTICS_LOG']=$taskLog
    }
    $script:taskProcess=[System.Diagnostics.Process]::Start($info)
    if (-not $FileLog) {
        $script:taskStream=[System.IO.FileStream]::new($taskLog,[System.IO.FileMode]::Create,[System.IO.FileAccess]::Write,[System.IO.FileShare]::ReadWrite,1,$true)
        $script:taskCopy=$taskProcess.StandardError.BaseStream.CopyToAsync($taskStream)
    }
    Wait-Rejected { (Read-RejectedLog).Contains('STATE kind=Snapshot') }
    $script:taskMain=[PushSmokeInput]::FindMain($taskProcess.Id)
    Capture-Rejected "$Name-ready.png" $taskMain
}
function Stop-Rejected {
    if (-not $taskProcess) { return }
    if (-not $taskProcess.HasExited) { [void][PushSmokeInput]::SendMessageW(([PushSmokeInput]::FindMain($taskProcess.Id)),0x10,[IntPtr]::Zero,[IntPtr]::Zero) }
    if (-not $taskProcess.WaitForExit(5000)) { $taskProcess.Kill(); $taskProcess.WaitForExit() }
    try {
        if ($taskCopy -and -not $taskCopy.Wait(5000)) {
            $taskProcess.StandardError.Close()
            throw 'The isolated client did not close its diagnostic stream.'
        }
    } finally {
        if ($taskStream) { $taskStream.Dispose() }
        $script:taskProcess=$null
    }
}
function Push-Rejected {
    $selections=[regex]::Matches((Read-RejectedLog),'PUSH kind=PushSelection').Count
    [PushSmokeInput]::Click($taskMain,600,134)
    [PushSmokeInput]::Key($taskMain,75,$true,$true)
    Wait-Rejected { (Find-Rejected 'Push Commits to rejection-fixture') -ne [IntPtr]::Zero -and [regex]::Matches((Read-RejectedLog),'PUSH kind=PushSelection').Count -gt $selections }
    $push=Find-Rejected 'Push Commits to rejection-fixture'
    Capture-Rejected 'push-ready.png' $push
    [PushSmokeInput]::Click($push,635,517)
    Wait-Rejected { (Find-Rejected 'Push Commits to rejection-fixture') -eq [IntPtr]::Zero }
}
function Await-Rejection {
    # GPUI creates the native window before its view attaches native ownership.
    Wait-Rejected { $ready=Find-Rejected 'Push Rejected'; $ready -ne [IntPtr]::Zero -and -not [PushSmokeInput]::IsWindowEnabled($taskMain) -and [PushSmokeInput]::GetWindow($ready,4) -eq $taskMain }
    $script:taskDialog=Find-Rejected 'Push Rejected'
    if ([PushSmokeInput]::IsWindowEnabled($taskMain)) { throw 'The rejection dialog did not disable its owner.' }
    if ([PushSmokeInput]::GetWindow($taskDialog,4) -ne $taskMain) { throw 'The rejection dialog has the wrong native owner.' }
}
function Advance-Rejected([string] $Marker) {
    $null=Test-RejectedGit $taskWriter @('fetch','origin')
    $null=Test-RejectedGit $taskWriter @('reset','--hard','origin/main')
    [System.IO.File]::WriteAllText((Join-Path $taskWriter "$Marker-remote.txt"),"remote $Marker`n")
    $null=Test-RejectedGit $taskWriter @('add','.')
    $null=Test-RejectedGit $taskWriter @('commit','-m',"Remote $Marker")
    $null=Test-RejectedGit $taskWriter @('push')
    [System.IO.File]::WriteAllText((Join-Path $taskRepo "$Marker-local.txt"),"local $Marker`n")
    $null=Test-RejectedGit $taskRepo @('add','.')
    $null=Test-RejectedGit $taskRepo @('commit','-m',"Local $Marker")
    Start-Sleep -Milliseconds 700
}
function Wait-Pushed {
    Wait-Rejected { (Test-RejectedGit $taskRemote @('rev-parse','refs/heads/main')) -eq (Test-RejectedGit $taskRepo @('rev-parse','HEAD')) }
    Wait-Rejected { (Read-RejectedLog) -match 'FEEDBACK error=false message=' }
}
