param()
$ErrorActionPreference = 'Stop'

$repo = (Resolve-Path (Join-Path $PSScriptRoot '..\..\..')).Path
$sandbox = Join-Path ([System.IO.Path]::GetTempPath()) ("harbor-todo-widget-offline-" + [guid]::NewGuid().ToString('N'))
$target = Join-Path $sandbox 'target'
$core = Join-Path $sandbox 'todo-core'
$layout = Join-Path $sandbox 'widget-layout'
$widget = Join-Path $sandbox 'todo-widget'

function Copy-Crate([string]$source, [string]$destination, [string[]]$names) {
    New-Item -ItemType Directory -Path $destination -Force | Out-Null
    foreach ($name in $names) {
        Copy-Item -LiteralPath (Join-Path $source $name) -Destination $destination -Recurse
    }
}

try {
    Copy-Crate (Join-Path $repo 'crates\todo-core') $core @('Cargo.toml', 'README.md', 'schema', 'src', 'tests')
    Copy-Crate (Join-Path $repo 'crates\widget-layout') $layout @('Cargo.toml', 'src')
    Copy-Crate (Join-Path $repo 'crates\todo-widget') $widget @('Cargo.toml', 'README.md', 'src')

    $env:CARGO_TARGET_DIR = $target
    & cargo test --offline --manifest-path (Join-Path $widget 'Cargo.toml') -- --test-threads=4
    if ($LASTEXITCODE -ne 0) {
        throw "Isolated offline todo-widget cargo test exited with code $LASTEXITCODE"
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
