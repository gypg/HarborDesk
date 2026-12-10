[CmdletBinding()]
param([switch]$Offline)

# Build the distributable executable without embedding the checkout or user profile.
# Source paths remain useful in panic messages on other machines.
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
$previous = $env:CARGO_ENCODED_RUSTFLAGS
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
    $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]31
    $arguments = @('build','--release','--locked','--target','x86_64-pc-windows-msvc','-p','harbor-dock-preview')
    if ($Offline) { $arguments += '--offline' }
    & cargo @arguments
    if ($LASTEXITCODE -ne 0) { throw "cargo build exited with $LASTEXITCODE" }
    Write-Output (Join-Path $targetDir 'x86_64-pc-windows-msvc/release/HarborDock.exe')
} finally {
    $env:CARGO_ENCODED_RUSTFLAGS = $previous
    Pop-Location
}
