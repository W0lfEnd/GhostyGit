$ErrorActionPreference = 'Stop'
if ($env:RUSTGIT_ISOLATED_DESKTOP -ne '1') {
    & (Join-Path $PSScriptRoot 'native-desktop.ps1') -TestScript $PSCommandPath -OutputPath 'artifacts/image-session-native.log'
    if ($LASTEXITCODE -ne 0) { throw 'The isolated image session test failed.' }
    return
}

$taskRoot = Split-Path -Parent $PSScriptRoot
$taskRepo = Join-Path $taskRoot ('.references/image-session-' + [guid]::NewGuid().ToString('N'))
$taskData = $taskRepo + '-app-data'
$taskArtifacts = Join-Path $taskRoot 'artifacts/image-session-smoke'
[IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
$taskResult = Join-Path $taskArtifacts 'result.json'
$a = '18446744073709551613'
$b = '18446744073709551612'
$c = '18446744073709551611'
$diff = '18446744073709551614'
& python (Join-Path $PSScriptRoot 'create-fixture.py') $taskRepo
if ($LASTEXITCODE -ne 0) { throw 'Cannot create the image session fixture.' }
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')

function Write-Image([string] $Name, [int] $R, [int] $G, [int] $B) {
    & python -c 'from PIL import Image; from sys import argv; Image.new("RGB",(180,120),tuple(map(int,argv[2:]))).save(argv[1])' (Join-Path $taskRepo $Name) $R $G $B
    if ($LASTEXITCODE -ne 0) { throw 'Cannot write an image fixture.' }
}

function Bounds([string] $Pattern) {
    $matches = [regex]::Matches((Read-RejectedLog), $Pattern)
    if (-not $matches.Count) { return $null }
    return [int[]]@(1,2,3,4 | ForEach-Object {
        [math]::Round([double]$matches[-1].Groups[$_].Value)
    })
}

function Tab([string] $Id) {
    Bounds "EDITOR_TAB id=$Id x=([\d.-]+) y=([\d.-]+) width=([\d.]+) height=([\d.]+)"
}

function Click-Tab([string] $Id, [switch] $Context) {
    Wait-Rejected { $null -ne (Tab $Id) }
    $area = Tab $Id
    $x = [int]($area[0] + $area[2] / 2)
    $y = [int]($area[1] + $area[3] / 2)
    if ($Context) { [PushSmokeInput]::RightClick($taskMain,$x,$y) }
    else { [PushSmokeInput]::Click($taskMain,$x,$y) }
    Start-Sleep -Milliseconds 180
}

function Open-ProjectImage([string] $Name) {
    $pattern = 'PROJECT_ROW index=\d+ path="' + [regex]::Escape($Name) + '" directory=false expanded=false x=([\d.-]+) y=([\d.-]+) width=([\d.]+) height=([\d.]+)'
    Wait-Rejected { $null -ne (Bounds $pattern) }
    $area = Bounds $pattern
    $x = $area[0] + 80
    $y = [int]($area[1] + $area[3]/2)
    [PushSmokeInput]::Click($taskMain,$x,$y)
    Start-Sleep -Milliseconds 64
    [PushSmokeInput]::Click($taskMain,$x,$y)
}

function Read-Layout {
    $layoutFile = Get-ChildItem (Join-Path $taskData 'projects') -Filter '*.editors.json' | Select-Object -First 1
    if (-not $layoutFile) { throw 'The image session was not saved.' }
    return (Get-Content -LiteralPath $layoutFile.FullName -Raw | ConvertFrom-Json).layout
}

Write-Image 'a-image.png' 200 45 83
Write-Image 'b-image.png' 20 130 215
Write-Image 'c-image.png' 100 140 50
$null = Test-RejectedGit $taskRepo @('add', 'a-image.png', 'b-image.png', 'c-image.png')
$null = Test-RejectedGit $taskRepo @('commit','-m','Add image session fixtures')
Write-Image 'a-image.png' 35 118 213

try {
    Start-Rejected 'image-session-start' -FileLog
    [PushSmokeInput]::Click($taskMain,19,103)
    Open-ProjectImage 'a-image.png'
    Wait-Rejected { (Read-RejectedLog).Contains("EDITOR active=$a ") }
    Wait-Rejected { (Read-RejectedLog).Contains('IMAGE_PREVIEW sides=1 decoded=1') }
    [PushSmokeInput]::Keys($taskMain,[int[]]@(40,13))
    Start-Sleep -Milliseconds 250
    if ((Read-RejectedLog).Contains("EDITOR active=$b ")) { throw 'The Project tree kept focus after opening an image.' }
    Open-ProjectImage 'b-image.png'
    Wait-Rejected { (Read-RejectedLog).Contains("EDITOR active=$b ") }
    Click-Tab $b -Context
    [PushSmokeInput]::Keys($taskMain,[int[]]@(35,38,13))
    Wait-Rejected { (Read-RejectedLog).Contains("TAB_MENU action=Pin target=Editor($b)") }
    [PushSmokeInput]::Click($taskMain,162,157)
    Wait-Rejected { (Read-RejectedLog).Contains("EDITOR active=$diff ") }
    Stop-Rejected

    $layout = Read-Layout
    if ($layout.primary.tabs.id -contains [uint64]$diff) { throw 'The temporary working diff was saved in the session.' }
    if (@($layout.images.PSObject.Properties).Count -ne 2) { throw 'The saved layout does not contain both image paths.' }
    if (-not ($layout.primary.tabs | Where-Object {$_.id -eq [uint64]$b -and $_.pinned})) { throw 'The image pin was not saved.' }

    Start-Rejected 'image-session-inactive' -FileLog -WithoutProject
    Wait-Rejected { (Read-RejectedLog) -match 'EDITOR_SESSION restored .* images=2' }
    Wait-Rejected { $null -ne (Tab $a) -and $null -ne (Tab $b) }
    if ((Read-RejectedLog).Contains('IMAGE_PREVIEW sides=')) { throw 'The inactive images decoded during startup.' }
    if ($null -ne (Tab $diff)) { throw 'The temporary diff reappeared after restart.' }
    Click-Tab $b
    Wait-Rejected { (Read-RejectedLog).Contains('IMAGE_PREVIEW sides=1 decoded=1') }
    [PushSmokeInput]::Click($taskMain,19,103)
    Open-ProjectImage 'c-image.png'
    Wait-Rejected { (Read-RejectedLog).Contains("EDITOR active=$c order=[0, $b, $a, $c]") }
    Click-Tab $a
    Stop-Rejected

    $layout = Read-Layout
    if ($layout.primary.selected -ne [uint64]$a) { throw 'The active image was not saved.' }
    Write-Image 'a-image.png' 18 177 109
    Start-Rejected 'image-session-active' -FileLog -WithoutProject
    Wait-Rejected { (Read-RejectedLog).Contains("EDITOR active=$a ") -and (Read-RejectedLog).Contains('IMAGE_PREVIEW sides=1 decoded=1') }
    Capture-Rejected 'restored-image.png' $taskMain
    if ([regex]::Matches((Read-RejectedLog),'IMAGE_PREVIEW sides=').Count -ne 1) { throw 'An inactive image decoded after restart.' }
    & python -c 'from PIL import Image; from sys import argv; assert Image.open(argv[1]).convert("RGB").getpixel((900,480)) == (18,177,109)' (Join-Path $taskArtifacts 'restored-image.png')
    if ($LASTEXITCODE -ne 0) { throw 'The restored tab did not show the current image on disk.' }
    Click-Tab 0
    Wait-Rejected { (Read-RejectedLog).Contains('IMAGE_PREVIEW released_bytes=') }
    [ordered]@{result='passed'; fixture=$taskRepo; images_remain_cold=$true; image_pin=$true; temporary_diff_excluded=$true; slot_ids_preserved=$true; current_image_loaded=$true; hidden_pixels_released=$true} |
        ConvertTo-Json | Tee-Object -FilePath $taskResult
} catch {
    if ($taskProcess -and -not $taskProcess.HasExited) { Capture-Rejected 'failure.png' $taskMain }
    [ordered]@{result='failed'; fixture=$taskRepo; error=$_.Exception.Message} | ConvertTo-Json | Set-Content -LiteralPath $taskResult
    throw
} finally {
    Stop-Rejected
}
