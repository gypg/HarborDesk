[CmdletBinding()]
param(
    [switch]$Offline,
    [ValidateRange(0, 1048576)]
    [decimal]$PeakCGiB,
    [ValidateRange(0, 1048576)]
    [decimal]$PeakFGiB,
    [string]$RunLabel,
    [string]$RunId,
    [string]$EvidenceRoot,
    [string]$CacheLedgerRoot
)

# Build the distributable executable without embedding the checkout or user profile.
# Source paths remain useful in panic messages on other machines.
$ErrorActionPreference = 'Stop'
Import-Module (Join-Path $PSScriptRoot 'BuildGuard.psm1') -Force
$root = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
Push-Location -LiteralPath $root
try {
    $targetDir = $env:CARGO_TARGET_DIR
    if (!$targetDir) { $targetDir = Join-Path $root 'target' }
    $targetDir = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($targetDir)
    $cargoHome = $env:CARGO_HOME
    if (!$cargoHome) { $cargoHome = Join-Path $env:USERPROFILE '.cargo' }
    $rustupHome = $env:RUSTUP_HOME
    if (!$rustupHome) { $rustupHome = Join-Path $env:USERPROFILE '.rustup' }
    $flags = @('-Ctarget-feature=+crt-static', '-Clink-arg=/Brepro', '-Clink-arg=/PDBALTPATH:%_PDB%',
        "--remap-path-prefix=$($env:USERPROFILE)=/build-user", "--remap-path-prefix=$root=/src/HarborDesk",
        "--remap-path-prefix=$cargoHome=/cargo", "--remap-path-prefix=$rustupHome=/rustup",
        "--remap-path-prefix=$targetDir=/target")
    $arguments = @('build','--release','--locked','--target','x86_64-pc-windows-msvc','-p','harbor-dock-preview')
    if ($Offline) { $arguments += '--offline' }
    $cPeak = $null
    if ($PSBoundParameters.ContainsKey('PeakCGiB')) { $cPeak = $PeakCGiB }
    $fPeak = $null
    if ($PSBoundParameters.ContainsKey('PeakFGiB')) { $fPeak = $PeakFGiB }
    Invoke-HarborGuardedBuild -SourceRoot $root -TargetDir $targetDir -CargoArguments $arguments `
        -RustFlags $flags -RunLabel $RunLabel -RunId $RunId -EvidenceRoot $EvidenceRoot `
        -CacheLedgerRoot $CacheLedgerRoot -PeakCGiB $cPeak -PeakFGiB $fPeak
    Write-Output (Join-Path $targetDir 'x86_64-pc-windows-msvc/release/HarborDock.exe')
} finally {
    Pop-Location
}
