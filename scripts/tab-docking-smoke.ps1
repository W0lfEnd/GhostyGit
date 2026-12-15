$ErrorActionPreference = 'Stop'
if ($env:RUSTGIT_ISOLATED_DESKTOP -ne '1') {
    & (Join-Path $PSScriptRoot 'native-desktop.ps1') -TestScript $PSCommandPath -OutputPath 'artifacts/tab-docking-native.log'
    if ($LASTEXITCODE -ne 0) { throw 'The native docking test failed.' }
    return
}

$taskRoot = Split-Path -Parent $PSScriptRoot
$taskRepo = Join-Path $taskRoot ('.references/tab-docking-' + [guid]::NewGuid().ToString('N'))
$taskData = $taskRepo + '-app-data'
$taskArtifacts = Join-Path $taskRoot 'artifacts/tab-docking-smoke'
[IO.Directory]::CreateDirectory($taskArtifacts) | Out-Null
$taskResult = Join-Path $taskArtifacts 'result.json'
& python (Join-Path $PSScriptRoot 'create-fixture.py') $taskRepo
if ($LASTEXITCODE -ne 0) { throw 'Cannot create the docking fixture.' }
. (Join-Path $PSScriptRoot 'native-input.ps1')
. (Join-Path $PSScriptRoot 'rejected-push-harness.ps1')

function Bounds([string] $Pattern) {
    $matches = [regex]::Matches((Read-RejectedLog), $Pattern + ' x=([\d.-]+) y=([\d.-]+) width=([\d.]+) height=([\d.]+)')
    if ($matches.Count) {
        return [int[]]@(1..4 | ForEach-Object { [math]::Round([double]$matches[-1].Groups[$_].Value) })
    }
    return $null
}

function Click-Project([string] $Path, [int] $Inset, [switch] $Double) {
    $pattern = 'PROJECT_ROW index=\d+ path=' + [regex]::Escape(($Path | ConvertTo-Json -Compress)) + ' directory=(?:true|false) expanded=(?:true|false)'
    Wait-Rejected { $null -ne (Bounds $pattern) }
    $row = Bounds $pattern
    [PushSmokeInput]::Click($taskMain,($row[0]+$Inset),($row[1]+12))
    if ($Double) {
        Start-Sleep -Milliseconds 66
        [PushSmokeInput]::Click($taskMain,($row[0]+$Inset),($row[1]+12))
    }
}

function Mouse([int] $Message, [int] $Flags, [int] $X, [int] $Y) {
    [void][PushSmokeInput]::SendMessageW($taskMain,$Message,[IntPtr]$Flags,[IntPtr](($X -band 0xffff) + ($Y -shl 16)))
}

try {
    Start-Rejected 'tab-docking' -FileLog
    [PushSmokeInput]::Click($taskMain,19,103)
    Click-Project 'README.md' 78 -Double
    Wait-Rejected { $null -ne (Bounds 'EDITOR_TAB id=1') }
    Click-Project 'src' 40
    Click-Project "src$([IO.Path]::DirectorySeparatorChar)main.rs" 90 -Double
    Wait-Rejected { $null -ne (Bounds 'EDITOR_TAB id=2') }
    $file = Join-Path $taskRepo 'src/main.rs'
    $original = [IO.File]::ReadAllText($file)
    [PushSmokeInput]::Key($taskMain,35,$false,$true)
    [PushSmokeInput]::Type($taskMain,'// moved edit')
    Wait-Rejected { (Read-RejectedLog).Contains('EDITOR changed id=2 dirty=true') }

    $logTab = Bounds 'EDITOR_TAB id=0'
    $anchor = Bounds 'EDITOR_TAB id=1'
    $tab = Bounds 'EDITOR_TAB id=2'
    $gap = $logTab[0]+$logTab[2]+1
    $above = $anchor[1]-7
    $x = $tab[0]+35
    $y = $tab[1]+12
    Mouse 0x200 0 $x $y
    Mouse 0x201 1 $x $y
    Mouse 0x200 1 ($gap+12) ($above+3)
    Mouse 0x200 1 $gap $above
    Capture-Rejected 'hint-between.png' $taskMain
    $sample = "from PIL import Image; from sys import argv; im=Image.open(argv[1]).convert('RGB'); assert im.getpixel(($($gap+20),$y)) == (64,74,87)"
    & python -c $sample (Join-Path $taskArtifacts 'hint-between.png')
    if ($LASTEXITCODE -ne 0) { throw 'The strip did not reserve the insertion position.' }
    Mouse 0x202 0 $gap $above
    Wait-Rejected { (Read-RejectedLog).Contains('EDITOR reordered order=[0, 2, 1]') }
    Wait-Rejected { (Bounds 'EDITOR_TAB id=2')[0] -lt (Bounds 'EDITOR_TAB id=1')[0] }

    $anchor = Bounds 'EDITOR_TAB id=1'
    $tab = Bounds 'EDITOR_TAB id=2'
    $below = $anchor[1]+$anchor[3]+8
    [PushSmokeInput]::Drag($taskMain,($tab[0]+35),($tab[1]+12),($anchor[0]+$anchor[2]+15),$below)
    Wait-Rejected { (Read-RejectedLog).Contains('EDITOR reordered order=[0, 1, 2]') }
    Wait-Rejected { (Bounds 'EDITOR_TAB id=2')[0] -gt (Bounds 'EDITOR_TAB id=1')[0] }

    $sideCases = @(
        @{ side='Left'; x=408; y=450; inside='(420,400)'; outside='(1350,400)'; vertical=$false; leading=$true },
        @{ side='Right'; x=1470; y=450; inside='(1350,400)'; outside='(420,400)'; vertical=$false; leading=$false },
        @{ side='Top'; x=925; y=135; inside='(940,160)'; outside='(940,770)'; vertical=$true; leading=$true },
        @{ side='Bottom'; x=925; y=813; inside='(940,770)'; outside='(940,160)'; vertical=$true; leading=$false }
    )
    $group = 0
    foreach ($case in $sideCases) {
        $group++
        $tab = Bounds 'EDITOR_TAB id=2'
        $x = $tab[0]+35
        $y = $tab[1]+12
        Mouse 0x200 0 $x $y
        Mouse 0x201 1 $x $y
        Mouse 0x200 1 $case.x $case.y
        Capture-Rejected ('hint-' + $case.side + '.png') $taskMain
        $screenshot = Join-Path $taskArtifacts ('hint-' + $case.side + '.png')
        $sample = "from PIL import Image; from sys import argv; im=Image.open(argv[1]).convert('RGB'); assert im.getpixel($($case.inside)) == (64,74,87) and im.getpixel($($case.outside)) != (64,74,87)"
        & python -c $sample $screenshot
        if ($LASTEXITCODE -ne 0) { throw "The $($case.side) hint covered the wrong part of the editor." }
        Mouse 0x202 0 $case.x $case.y
        $down = $case.vertical.ToString().ToLowerInvariant()
        $split = "EDITOR_SPLIT group=$group source=0 id=2 down=$down moved=true"
        Wait-Rejected { (Read-RejectedLog).Contains($split) }
        $groupPattern = "EDITOR_GROUP_TAB group=$group id=2"
        Wait-Rejected { $null -ne (Bounds $groupPattern) }
        $moved = Bounds $groupPattern
        $primary = Bounds 'EDITOR_TAB id=1'
        $axis = [int]$case.vertical
        $distance = $moved[$axis] - $primary[$axis]
        if ([Math]::Abs($distance) -lt 150 -or ($distance -lt 0) -ne $case.leading) {
            throw "The new pane is on the wrong side after dropping at $($case.side)."
        }
        $destination = if ($case.vertical) { 940 } elseif ($case.leading) { 1230 } else { 670 }
        $destinationY = if (-not $case.vertical) { 460 } elseif ($case.leading) { 695 } else { 255 }
        $offset = (Read-RejectedLog).Length
        [PushSmokeInput]::Drag($taskMain,($moved[0]+35),($moved[1]+12),$destination,$destinationY)
        Wait-Rejected { (Read-RejectedLog).IndexOf('EDITOR active=2 order=[0, 1, 2]', $offset) -ge $offset }
        Start-Sleep -Milliseconds 250
    }

    $anchor = Bounds 'EDITOR_TAB id=1'
    $priorFileX = (Bounds 'EDITOR_TAB id=2')[0]
    [PushSmokeInput]::Drag($taskMain,($anchor[0]+35),($anchor[1]+12),-40,260)
    Wait-Rejected { (Find-Rejected 'README.md') -ne [IntPtr]::Zero -and (Read-RejectedLog).Contains('EDITOR_WINDOW group=5 id=1 moved=true') }
    $floating = Find-Rejected 'README.md'
    Wait-Rejected { $null -ne (Bounds 'EDITOR_GROUP_TAB group=5 id=1') }
    Wait-Rejected { (Bounds 'EDITOR_TAB id=2')[0] -lt ($priorFileX-35) }
    $origin = [PushSmokeInput+Point]::new()
    $destination = [PushSmokeInput+Point]::new()
    $destination.X = 450
    $destination.Y = 340
    if (-not [PushSmokeInput]::ClientToScreen($taskMain,[ref]$origin) -or -not [PushSmokeInput]::ClientToScreen($floating,[ref]$destination)) {
        throw 'Cannot locate the detached editor content.'
    }
    $destX = $destination.X-$origin.X
    $destY = $destination.Y-$origin.Y
    $tab = Bounds 'EDITOR_TAB id=2'
    $x = $tab[0]+35
    $y = $tab[1]+12
    Mouse 0x200 0 $x $y
    Mouse 0x201 1 $x $y
    Mouse 0x200 1 ($x+15) ($y+62)
    Mouse 0x200 1 $destX $destY
    Capture-Rejected 'hint-detached.png' $floating
    & python -c 'from PIL import Image; from sys import argv; assert Image.open(argv[1]).convert("RGB").getpixel((450,340)) == (64,74,87)' (Join-Path $taskArtifacts 'hint-detached.png')
    if ($LASTEXITCODE -ne 0) { throw 'The detached editor did not show the docking hint.' }
    Mouse 0x202 0 $destX $destY
    Wait-Rejected { $null -ne (Bounds 'EDITOR_GROUP_TAB group=5 id=2') }
    [PushSmokeInput]::Key($floating,83,$false,$true)
    Wait-Rejected { [IO.File]::ReadAllText($file) -eq ($original+'// moved edit') }
    $floatingAnchor = Bounds 'EDITOR_GROUP_TAB group=5 id=1'
    $floatingFile = Bounds 'EDITOR_GROUP_TAB group=5 id=2'
    [PushSmokeInput]::Drag($floating,($floatingFile[0]+35),($floatingFile[1]+12),($floatingAnchor[0]+15),($floatingAnchor[1]+12))
    Wait-Rejected { (Bounds 'EDITOR_GROUP_TAB group=5 id=2')[0] -lt (Bounds 'EDITOR_GROUP_TAB group=5 id=1')[0] }
    $floatingFile = Bounds 'EDITOR_GROUP_TAB group=5 id=2'
    [PushSmokeInput]::Drag($floating,($floatingFile[0]+35),($floatingFile[1]+12),860,340)
    Wait-Rejected { (Read-RejectedLog).Contains('EDITOR_SPLIT group=6 source=5 id=2 down=false moved=true') }
    Wait-Rejected { $candidate = Bounds 'EDITOR_GROUP_TAB group=6 id=2'; $null -ne $candidate -and $candidate[0] -gt 400 }
    $secondary = Bounds 'EDITOR_GROUP_TAB group=6 id=2'
    $divider = $secondary[0]-11
    [PushSmokeInput]::Drag($floating,$divider,240,($divider+90),240)
    Wait-Rejected { (Bounds 'EDITOR_GROUP_TAB group=6 id=2')[0] -gt ($secondary[0]+65) }
    $resized = Bounds 'EDITOR_GROUP_TAB group=6 id=2'
    Capture-Rejected 'detached-split.png' $floating
    [PushSmokeInput]::Key($floating,35,$false,$true)
    [PushSmokeInput]::Type($floating,' + split window')
    Stop-Rejected
    if ([IO.File]::ReadAllText($file) -ne ($original+'// moved edit + split window')) {
        throw 'Closing the project lost a draft from the split window.'
    }
    $layoutFile = Get-ChildItem (Join-Path $taskData 'projects') -Filter '*.editors.json' | Select-Object -First 1
    $layout = (Get-Content -LiteralPath $layoutFile.FullName -Raw | ConvertFrom-Json).layout
    if ($layout.windows.'5'.tree.Split.second.Group -ne 6 -or $layout.windows.'5'.active -ne 6) {
        throw 'The layout did not save the detached split and its active pane.'
    }

    Start-Rejected 'tab-docking-restored' -FileLog -WithoutProject
    Wait-Rejected { (Find-Rejected 'main.rs') -ne [IntPtr]::Zero -and $null -ne (Bounds 'EDITOR_GROUP_TAB group=5 id=1') -and $null -ne (Bounds 'EDITOR_GROUP_TAB group=6 id=2') }
    $floating = Find-Rejected 'main.rs'
    $restored = Bounds 'EDITOR_GROUP_TAB group=6 id=2'
    if ([Math]::Abs($restored[0]-$resized[0]) -gt 3) { throw 'The detached divider moved after restart.' }
    Wait-Rejected { (Read-RejectedLog).Contains('EDITOR_SESSION loaded id=1') -and (Read-RejectedLog).Contains('EDITOR_SESSION loaded id=2') }
    [PushSmokeInput]::RightClick($floating,($restored[0]+32),($restored[1]+11))
    Start-Sleep -Milliseconds 160
    [PushSmokeInput]::Keys($floating,[int[]]@(35,38,38,38,13))
    Wait-Rejected { (Read-RejectedLog).Contains('TAB_MENU action=UnsplitAll target=Group(6, 2)') -and $null -ne (Bounds 'EDITOR_GROUP_TAB group=6 id=1') }
    $merged = Bounds 'EDITOR_GROUP_TAB group=6 id=2'
    [PushSmokeInput]::Drag($floating,($merged[0]+35),($merged[1]+12),860,340)
    Wait-Rejected { (Read-RejectedLog).Contains('EDITOR_SPLIT group=7 source=6 id=2 down=false moved=true') -and $null -ne (Bounds 'EDITOR_GROUP_TAB group=7 id=2') }
    $oldPane = Bounds 'EDITOR_GROUP_TAB group=6 id=1'
    [PushSmokeInput]::Click($floating,($oldPane[0]+32),($oldPane[1]+11))
    Start-Sleep -Milliseconds 160
    [PushSmokeInput]::Key($floating,115,$false,$true)
    Wait-Rejected { (Bounds 'EDITOR_GROUP_TAB group=7 id=2')[0] -lt 20 }
    if ((Find-Rejected 'main.rs') -eq [IntPtr]::Zero) { throw 'Closing one pane closed the detached window.' }
    [PushSmokeInput]::Key($floating,115,$false,$true)
    Wait-Rejected { (Find-Rejected 'main.rs') -eq [IntPtr]::Zero }
    [ordered]@{result='passed'; fixture=$taskRepo; precise_strip_order=$true; strip_tolerance=$true; detached_strip_order=$true; split_edges=@('Left','Right','Top','Bottom'); hint_pixels=$true; center_transfer=$true; detached_content_dock=$true; unsaved_edits_preserved=$true; detached_split=$true; detached_layout_restored=$true; detached_unsplit=$true; detached_pane_lifecycle=$true} |
        ConvertTo-Json | Tee-Object -FilePath $taskResult
} catch {
    if ($taskProcess -and -not $taskProcess.HasExited) { Capture-Rejected 'failure.png' $taskMain }
    [ordered]@{result='failed'; fixture=$taskRepo; error=$_.Exception.Message} | ConvertTo-Json | Set-Content -LiteralPath $taskResult
    throw
} finally {
    Stop-Rejected
}
