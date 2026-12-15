param(
    [Parameter(ValueFromRemainingArguments = $true)]
    [string[]] $CargoArguments
)

$ErrorActionPreference = 'Stop'
$taskCargoCommand = Get-Command cargo -ErrorAction SilentlyContinue
$taskCargo = if ($taskCargoCommand) { $taskCargoCommand.Source } else { Join-Path $env:USERPROFILE '.cargo\bin\cargo.exe' }
if (-not (Test-Path -LiteralPath $taskCargo)) { throw 'Install stable Rust before building the application.' }

if (-not $env:GPUI_FXC_PATH -or -not (Test-Path -LiteralPath $env:GPUI_FXC_PATH)) {
    $taskSdkRoot = Join-Path ${env:ProgramFiles(x86)} 'Windows Kits\10\bin'
    $taskCompiler = Get-ChildItem -LiteralPath $taskSdkRoot -Directory |
        Where-Object { $_.Name -match '^\d+\.\d+\.\d+\.\d+$' } |
        Sort-Object { [version] $_.Name } -Descending |
        ForEach-Object { Join-Path $_.FullName 'x64\fxc.exe' } |
        Where-Object { Test-Path -LiteralPath $_ } |
        Select-Object -First 1
    if (-not $taskCompiler) { throw 'Install a Windows SDK with the x64 HLSL compiler.' }
    $env:GPUI_FXC_PATH = $taskCompiler
}

& $taskCargo @CargoArguments
exit $LASTEXITCODE
