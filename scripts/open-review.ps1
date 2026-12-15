param([string] $Repository)
$ErrorActionPreference = 'Stop'
$taskRoot = Split-Path -Parent $PSScriptRoot
$taskArtifacts = Join-Path $taskRoot 'artifacts'
$taskStatePath = Join-Path $taskArtifacts 'live-client.json'
[System.IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
if (-not $Repository) {
    $Repository = (Get-Content -LiteralPath $taskStatePath -Raw | ConvertFrom-Json).repository
}
$taskExecutable = Join-Path $taskRoot 'target\release\ghostygit.exe'
$taskLog = Join-Path $taskArtifacts ('live-client-' + (Get-Date -Format 'yyyyMMdd-HHmmss') + '.log')
$taskData = Join-Path $taskRoot '.references\live-client-data'
$null = [System.IO.Directory]::CreateDirectory($taskData)
$taskInfo = [System.Diagnostics.ProcessStartInfo]::new()
$taskInfo.FileName = $taskExecutable
$taskInfo.ArgumentList.Add([System.IO.Path]::GetFullPath($Repository))
$taskInfo.UseShellExecute = $false
$taskInfo.Environment['RUSTGIT_WATCH_DIAGNOSTICS'] = '1'
$taskInfo.Environment['RUSTGIT_DIAGNOSTICS_LOG'] = $taskLog
$taskInfo.Environment['RUSTGIT_DATA_DIR'] = $taskData
$taskApp = [System.Diagnostics.Process]::Start($taskInfo)
. (Join-Path $PSScriptRoot 'native-input.ps1')
$taskWindow = [IntPtr]::Zero
for ($taskAttempt=0; $taskAttempt -lt 100; $taskAttempt++) {
    if ($taskApp.HasExited) { throw "The review client exited. Read $taskLog" }
    $taskWindow = [PushSmokeInput]::FindMain($taskApp.Id)
    if ($taskWindow -ne [IntPtr]::Zero) { break }
    Start-Sleep -Milliseconds 100
}
if ($taskWindow -eq [IntPtr]::Zero) { throw "The review window did not open. Read $taskLog" }
[ordered]@{
    process_id = $taskApp.Id
    executable = $taskExecutable
    repository = [System.IO.Path]::GetFullPath($Repository)
    window_handle = $taskWindow.ToInt64()
    diagnostics_log = $taskLog
} | ConvertTo-Json | Set-Content -LiteralPath $taskStatePath
Get-Content -LiteralPath $taskStatePath
