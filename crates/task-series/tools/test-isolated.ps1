$ErrorActionPreference = 'Stop'

$repo = (Resolve-Path (Join-Path $PSScriptRoot '..\..\..')).Path
$sandbox = Join-Path ([System.IO.Path]::GetTempPath()) ("harbor-task-series-" + [guid]::NewGuid().ToString('N'))
$target = Join-Path $sandbox 'target'

function Copy-Crate([string]$source, [string]$destination, [string[]]$names) {
    New-Item -ItemType Directory -Path $destination -Force | Out-Null
    foreach ($name in $names) {
        Copy-Item -LiteralPath (Join-Path $source $name) -Destination $destination -Recurse
    }
}

try {
    Copy-Crate (Join-Path $repo 'crates\todo-core') (Join-Path $sandbox 'todo-core') @('Cargo.toml', 'src')
    Copy-Crate (Join-Path $repo 'crates\task-recurrence') (Join-Path $sandbox 'task-recurrence') @('Cargo.toml', 'src')
    Copy-Crate (Join-Path $repo 'crates\task-series') (Join-Path $sandbox 'task-series') @('Cargo.toml', 'README.md', 'src')

    $env:CARGO_TARGET_DIR = $target
    & cargo test --offline --manifest-path (Join-Path $sandbox 'task-series\Cargo.toml') -- --test-threads=4
    if ($LASTEXITCODE -ne 0) {
        throw "Isolated offline task-series tests exited with code $LASTEXITCODE"
    }
}
finally {
    Remove-Item Env:CARGO_TARGET_DIR -ErrorAction SilentlyContinue
    if (Test-Path -LiteralPath $sandbox) {
        for ($attempt = 0; $attempt -lt 8 -and (Test-Path -LiteralPath $sandbox); $attempt++) {
            try { Remove-Item -LiteralPath $sandbox -Recurse -Force -ErrorAction Stop } catch { Start-Sleep -Milliseconds 100 }
        }
    }
}
