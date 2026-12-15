$ErrorActionPreference = 'Stop'
if ($env:RUSTGIT_ISOLATED_DESKTOP -ne '1') {
    & (Join-Path $PSScriptRoot 'native-desktop.ps1') -TestScript $PSCommandPath -OutputPath 'artifacts/branding-native.log'
    if ($LASTEXITCODE -ne 0) { throw 'The isolated GhostyGit branding test failed.' }
    return
}

$taskRoot = Split-Path -Parent $PSScriptRoot
$taskRepo = Join-Path $taskRoot ('.references/branding-' + [guid]::NewGuid().ToString('N'))
$taskData = $taskRepo + '-app-data'
$taskArtifacts = Join-Path $taskRoot 'artifacts/branding-smoke'
$taskResult = Join-Path $taskArtifacts 'result.json'
[IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
[ordered]@{result='running';fixture=$taskRepo} | ConvertTo-Json | Set-Content -LiteralPath $taskResult

& python (Join-Path $PSScriptRoot 'create-fixture.py') $taskRepo
if ($LASTEXITCODE -ne 0) { throw 'Cannot create the branding fixture.' }
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')

Add-Type -AssemblyName System.Drawing
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class GhostyGitBranding {
    [DllImport("shell32.dll", CharSet=CharSet.Unicode)]
    public static extern uint ExtractIconExW(string file, int index, out IntPtr large, out IntPtr small, uint count);
    [DllImport("user32.dll", EntryPoint="GetClassLongPtrW")]
    public static extern IntPtr GetClassIcon(IntPtr window, int index);
    [DllImport("user32.dll")]
    public static extern bool DestroyIcon(IntPtr icon);
}
'@

function Save-Icon([IntPtr]$Handle, [string]$Name) {
    if ($Handle -eq [IntPtr]::Zero) { throw "Missing Windows icon $Name." }
    $icon = [Drawing.Icon]::FromHandle($Handle)
    try {
        $bitmap = $icon.ToBitmap()
        try { $bitmap.Save((Join-Path $taskArtifacts $Name),[Drawing.Imaging.ImageFormat]::Png) }
        finally { $bitmap.Dispose() }
    } finally { $icon.Dispose() }
}

$taskExecutable = if ($env:RUSTGIT_NATIVE_TEST_EXECUTABLE) {
    $env:RUSTGIT_NATIVE_TEST_EXECUTABLE
} else {
    Join-Path $taskRoot 'target/release/ghostygit.exe'
}
$taskAppData = Join-Path $taskData 'new-install'
$taskLegacyData = Join-Path $taskData 'older-install'
$taskLegacyFolder = Join-Path $taskLegacyData 'RustGit'
$taskRecent = Join-Path $taskAppData 'GhostyGit/recent-projects.json'
[IO.Directory]::CreateDirectory($taskAppData) | Out-Null
[IO.Directory]::CreateDirectory($taskLegacyFolder) | Out-Null
$large = [IntPtr]::Zero
$small = [IntPtr]::Zero
try {
    $version = (Get-Item -LiteralPath $taskExecutable).VersionInfo
    if ($version.FileDescription -cne 'GhostyGit' -or $version.ProductName -cne 'GhostyGit' -or
        $version.OriginalFilename -cne 'ghostygit.exe' -or -not $version.ProductVersion) {
        throw 'The executable has incomplete GhostyGit version information.'
    }
    if ([GhostyGitBranding]::ExtractIconExW($taskExecutable,0,[ref]$large,[ref]$small,1) -eq 0) {
        throw 'Windows did not extract the application icon from the executable.'
    }
    Save-Icon $large 'exe-large.png'
    Save-Icon $small 'exe-small.png'

    Start-Rejected 'ghostygit-new-install' -FileLog -DefaultDataAt $taskAppData
    Wait-Rejected { $taskMain -ne [IntPtr]::Zero -and (Test-Path -LiteralPath $taskRecent) }
    Save-Icon ([GhostyGitBranding]::GetClassIcon($taskMain,-14)) 'window-icon.png'
    $taskShellHash = (Get-FileHash -LiteralPath (Join-Path $taskArtifacts 'exe-large.png')).Hash
    $taskWindowHash = (Get-FileHash -LiteralPath (Join-Path $taskArtifacts 'window-icon.png')).Hash
    if ($taskShellHash -ne $taskWindowHash) { throw 'The window icon differs from the executable icon.' }
    Capture-Rejected 'main-window.png' $taskMain
    Stop-Rejected

    Copy-Item -LiteralPath $taskRecent -Destination (Join-Path $taskLegacyFolder 'recent-projects.json')
    $head = Test-RejectedGit $taskRepo @('rev-parse','HEAD')
    Start-Rejected 'ghostygit-legacy-install' -FileLog -WithoutProject -DefaultDataAt $taskLegacyData
    Wait-Rejected { (Read-RejectedLog).Contains("first_id=$head") }
    if ((Read-RejectedLog).Contains('STARTUP welcome')) { throw 'The legacy recent project was not restored.' }
    [ordered]@{
        result='passed'
        fixture=$taskRepo
        product=$version.ProductName
        version=$version.ProductVersion
        executable_icon_matches_window=$true
        new_settings_folder=$true
        legacy_recent_project_restored=$true
    } | ConvertTo-Json | Tee-Object -FilePath $taskResult
} catch {
    [ordered]@{result='failed';fixture=$taskRepo;error=$_.Exception.Message} | ConvertTo-Json | Set-Content -LiteralPath $taskResult
    throw
} finally {
    if ($large -ne [IntPtr]::Zero) { [void][GhostyGitBranding]::DestroyIcon($large) }
    if ($small -ne [IntPtr]::Zero) { [void][GhostyGitBranding]::DestroyIcon($small) }
    Stop-Rejected
}
