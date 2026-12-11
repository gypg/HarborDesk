param([string]$OutputDirectory)
$ErrorActionPreference = 'Stop'
$panelSource = $PSScriptRoot
$catalogSource = Join-Path (Split-Path -Parent $panelSource) 'update-catalog'
if (-not (Test-Path -LiteralPath $catalogSource -PathType Container)) { throw 'Sibling update-catalog crate is required' }
if ([string]::IsNullOrWhiteSpace($OutputDirectory)) {
    $OutputDirectory = Join-Path $env:TEMP ('HarborUpdatePanel-' + [guid]::NewGuid().ToString('N'))
}
if (Test-Path -LiteralPath $OutputDirectory) { throw 'OutputDirectory must be a new directory' }
$qaDirectory = [IO.Path]::GetFullPath($OutputDirectory)
New-Item -ItemType Directory -Path $qaDirectory | Out-Null
Copy-Item -LiteralPath $panelSource -Destination (Join-Path $qaDirectory 'update-panel') -Recurse
Copy-Item -LiteralPath $catalogSource -Destination (Join-Path $qaDirectory 'update-catalog') -Recurse
$manifest = Join-Path $qaDirectory 'Cargo.toml'
Set-Content -LiteralPath $manifest -Encoding utf8 -Value '[workspace]','members = ["update-panel", "update-catalog"]','resolver = "2"'
$oldRustFlags = $env:RUSTFLAGS
$oldRustDocFlags = $env:RUSTDOCFLAGS
function Invoke-CargoCheck {
    param([string[]]$CargoArguments, [string]$LogName)
    # Cargo writes progress to stderr even on success. PowerShell 5.1 wraps
    # those lines as ErrorRecords; assess the native exit code explicitly.
    $ErrorActionPreference = 'Continue'
    $logPath = Join-Path $qaDirectory $LogName
    Set-Content -LiteralPath $logPath -Value '' -Encoding utf8
    & cargo @CargoArguments 2>&1 | ForEach-Object { $_.ToString() } | Tee-Object -FilePath $logPath
    if ($LASTEXITCODE -ne 0) { throw ('Cargo check failed: ' + ($CargoArguments -join ' ')) }
}
try {
    $env:RUSTFLAGS = '-D warnings'
    $env:RUSTDOCFLAGS = '-D warnings'
    Invoke-CargoCheck -CargoArguments @('generate-lockfile', '--offline', '--manifest-path', $manifest) -LogName 'resolve.log'
    Invoke-CargoCheck -CargoArguments @('fmt', '--manifest-path', $manifest, '--all', '--', '--check') -LogName 'format.log'
    Invoke-CargoCheck -CargoArguments @('test', '--locked', '--offline', '--manifest-path', $manifest, '-p', 'harbor-update-panel', '-p', 'harbor-update-catalog') -LogName 'tests.log'
    Invoke-CargoCheck -CargoArguments @('run', '--locked', '--offline', '--manifest-path', $manifest, '-p', 'harbor-update-panel', '--bin', 'update-panel-self-check') -LogName 'native.log'
    Write-Output "PASS update-panel isolated qualification: $qaDirectory"
} finally {
    $env:RUSTFLAGS = $oldRustFlags
    $env:RUSTDOCFLAGS = $oldRustDocFlags
}
