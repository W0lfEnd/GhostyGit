# Run from PowerShell 7 on Windows at 100% display scaling.
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$out = Join-Path $root 'artifacts'
[void][IO.Directory]::CreateDirectory($out)
if ($env:RUSTGIT_ISOLATED_DESKTOP -ne '1') {
    & "$PSScriptRoot/native-desktop.ps1" -TestScript $PSCommandPath -OutputPath "$out/measure-clients.log"
    exit $LASTEXITCODE
}
$ghost = if ($env:GHOSTYGIT_EXE) { $env:GHOSTYGIT_EXE } else { "$root/target/release/ghostygit.exe" }
$rebased = "$root/.references/runtime/rebased-1.1.24/bin/rebased64.exe"
if (!(Test-Path $ghost) -or !(Test-Path $rebased)) { throw 'Install both clients first.' }
$run = Join-Path $out ('clients-' + [guid]::NewGuid().ToString('N'))
[void][IO.Directory]::CreateDirectory($run)
Write-Output $run
Add-Type -AssemblyName System.Drawing
Add-Type -ReferencedAssemblies 'System.Drawing.Common','System.Drawing.Primitives','System.Private.Windows.Core','System.Private.Windows.GdiPlus','System.Runtime.InteropServices' -TypeDefinition @'
using System;
using System.Drawing;
using System.Runtime.InteropServices;
public static class LogFrame {
    [StructLayout(LayoutKind.Sequential)]
    struct MemoryCountersEx2 {
        public uint size, faults;
        public UIntPtr peak, working, peakPaged, paged, peakNonPaged, nonPaged, pageFile, peakPageFile, commit, privateWorking;
        public ulong sharedCommit;
    }
    [DllImport("psapi.dll")] static extern bool GetProcessMemoryInfo(IntPtr process, out MemoryCountersEx2 memory, int size);
    public static ulong PrivateWorkingSet(IntPtr process) {
        if (!GetProcessMemoryInfo(process, out MemoryCountersEx2 memory, Marshal.SizeOf<MemoryCountersEx2>()))
            throw new InvalidOperationException("Cannot read process counters.");
        return memory.privateWorking.ToUInt64();
    }
    delegate bool Callback(IntPtr w, IntPtr p);
    [DllImport("user32.dll")] static extern bool EnumWindows(Callback cb, IntPtr p);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr w, out int pid);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr w);
    [DllImport("user32.dll")] static extern bool GetClientRect(IntPtr w, out Rectangle r);
    [DllImport("user32.dll")] static extern bool PrintWindow(IntPtr w, IntPtr dc, uint flags);
    [DllImport("user32.dll")] static extern bool MoveWindow(IntPtr w, int x, int y, int width, int height, bool paint);
    [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr w, uint msg, IntPtr wp, IntPtr lp);
    public static IntPtr Find(int pid) {
        IntPtr frame = IntPtr.Zero;
        EnumWindows((w,p) => {
            GetWindowThreadProcessId(w, out int owner);
            if (owner != pid || !IsWindowVisible(w)) return true;
            GetClientRect(w, out Rectangle r);
            if (r.Width < 950 || r.Height < 600) return true;
            if (r.Width != 1583 || r.Height != 919) MoveWindow(w, 40, 40, 1583, 919, true);
            frame = w;
            return false;
        }, IntPtr.Zero);
        return frame;
    }
    // Require bright log text (authors and dates) in at least six separate horizontal bands.
    public static bool Loaded(IntPtr w, Bitmap image) {
        using (var g = Graphics.FromImage(image)) {
            var dc = g.GetHdc();
            try { if (!PrintWindow(w, dc, 3)) return false; }
            finally { g.ReleaseHdc(dc); }
        }
        int rows = 0, gap = 10;
        for (int y = 125; y < 420; y++) {
            int ink = 0;
            for (int x = 780; x < 1190; x += 2)
                if (image.GetPixel(x,y).G > 130) ink++;
            if (ink >= 8) {
                if (gap >= 6) rows++;
                gap = 0;
            } else gap++;
        }
        return rows >= 6;
    }
}
'@
function Measure-Client([string]$client, [int]$trial) {
    $name = "$count-$client-$trial"
    $start = [Diagnostics.ProcessStartInfo]::new()
    $start.UseShellExecute = $false
    $start.ArgumentList.Add($repo)
    if ($client -eq 'GhostyGit') {
        $start.FileName = $ghost
        $start.Environment['RUSTGIT_DATA_DIR'] = "$folder/ghost"
    } else {
        $start.FileName = $rebased
        $start.Environment['REBASED_PROPERTIES'] = "$folder/idea.properties"
        $start.Environment['IDEA_PROPERTIES'] = "$folder/idea.properties"
    }
    $image = [Drawing.Bitmap]::new(1583,919)
    $frame = [IntPtr]::Zero
    $timer = [Diagnostics.Stopwatch]::StartNew()
    $app = [Diagnostics.Process]::Start($start)
    try {
        while ($true) {
            if ($app.HasExited) { throw "$name exited during startup." }
            $frame = [LogFrame]::Find($app.Id)
            if ($frame -and [LogFrame]::Loaded($frame,$image)) { break }
            if ($timer.Elapsed.TotalSeconds -gt 60) {
                $image.Save("$run/$name-timeout.png")
                throw "No history for $name."
            }
            Start-Sleep -Milliseconds 50
        }
        $ready = $timer.ElapsedMilliseconds
        $image.Save("$run/$name-ready.png")
        Write-Output "$name ready at $ready ms"
        Start-Sleep -Seconds 15
        foreach ($sample in 0..5) {
            if ($sample) { Start-Sleep -Seconds 1 }
            $app.Refresh()
            if ($app.HasExited) { throw "$name closed during sampling." }
            [pscustomobject]@{
                commits=$count; head=$head; client=$client; trial=$trial; ready_ms=$ready
                sample=$sample; elapsed_ms=$timer.ElapsedMilliseconds
                working_set=$app.WorkingSet64; private_bytes=$app.PrivateMemorySize64
                private_working_set=[LogFrame]::PrivateWorkingSet($app.Handle)
                peak_working_set=$app.PeakWorkingSet64; cpu_us=[long]($app.TotalProcessorTime.Ticks / 10)
            } | Export-Csv -Append -Path "$run/samples.csv"
        }
        if (![LogFrame]::Loaded($frame,$image)) { throw "History disappeared in $name." }
        $image.Save("$run/$name-idle.png")
    } finally {
        $image.Dispose()
        if (!$app.HasExited -and $client -eq 'Rebased' -and $frame) {
            $null = & "$PSScriptRoot/reference-ui-probe.ps1" -ProcessId $app.Id -Mode exit-reference
        } elseif (!$app.HasExited -and $frame) {
            [void][LogFrame]::PostMessageW($frame,0x10,[IntPtr]::Zero,[IntPtr]::Zero)
        }
        if (!$app.WaitForExit(15000)) { $app.Kill($true); throw "Failed to close $name." }
        $app.Dispose()
    }
}
foreach ($count in 24,100000) {
    $folder = Join-Path $run $count
    $repo = Join-Path $folder "history-$count"
    if ($count -eq 24) { & python "$PSScriptRoot/create-fixture.py" $repo }
    else { & python "$PSScriptRoot/create-history-fixture.py" $repo $count }
    if ($LASTEXITCODE) { throw 'Fixture creation failed.' }
    Add-Content -LiteralPath "$repo/.git/info/exclude" -Value '/.idea/'
    $head = git -C $repo rev-parse HEAD
    if ((git -C $repo rev-list --count HEAD) -ne $count) { throw 'Unexpected history size.' }
    $state = git -C $repo status --porcelain
    [void][IO.Directory]::CreateDirectory("$folder/config/options")
    $escaped = [Security.SecurityElement]::Escape($repo)
    "<application><component name='Trusted.Paths'><option name='TRUSTED_PROJECT_PATHS'><map><entry key='$escaped' value='true'/></map></option></component></application>" |
        Set-Content "$folder/config/options/trusted-paths.xml"
    '<application><component name="GeneralSettings"><option name="showTipsOnStartup" value="false" /><option name="confirmExit" value="false" /></component></application>' |
        Set-Content "$folder/config/options/ide.general.xml"
    $path = $folder.Replace('\','/')
    @("idea.config.path=$path/config","idea.system.path=$path/system","idea.plugins.path=$path/plugins","idea.log.path=$path/log","idea.initially.ask.config=never") |
        Set-Content "$folder/idea.properties"
    foreach ($trial in 1..3) {
        $clients = if (($trial -eq 2) -xor ($count -eq 24)) { 'Rebased','GhostyGit' } else { 'GhostyGit','Rebased' }
        foreach ($client in $clients) {
            Measure-Client $client $trial
            if ((git -C $repo rev-parse HEAD) -ne $head -or
                ((git -C $repo status --porcelain) -join "\n") -ne ($state -join "\n")) {
                throw 'The fixture changed during the run.'
            }
        }
    }
}
