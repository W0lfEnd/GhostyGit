param([Parameter(Mandatory=$true)][string]$TestScript,[Parameter(Mandatory=$true)][string]$OutputPath)
$ErrorActionPreference='Stop'
$env:RUSTGIT_ISOLATED_DESKTOP='1'
try {
    & $TestScript *> $OutputPath
    if(-not $?){exit 1}
    exit 0
} catch {
    $_|Out-String|Add-Content -LiteralPath $OutputPath
    exit 1
}
