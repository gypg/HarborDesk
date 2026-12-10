param()
$ErrorActionPreference = 'Stop'

$crate = Split-Path -Parent $PSScriptRoot
$sandbox = Join-Path ([System.IO.Path]::GetTempPath()) ("harbor-todo-core-offline-" + [guid]::NewGuid().ToString('N'))
$target = Join-Path $sandbox 'target'
$copy = Join-Path $sandbox 'crate'

try {
    New-Item -ItemType Directory -Path $copy -Force | Out-Null
    foreach ($name in @('Cargo.toml', 'README.md', 'src', 'tests', 'schema')) {
        Copy-Item -LiteralPath (Join-Path $crate $name) -Destination $copy -Recurse
    }

    $env:CARGO_TARGET_DIR = $target
    & cargo test --offline --manifest-path (Join-Path $copy 'Cargo.toml') -- --test-threads=4
    if ($LASTEXITCODE -ne 0) {
        throw "Isolated offline cargo test exited with code $LASTEXITCODE"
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
