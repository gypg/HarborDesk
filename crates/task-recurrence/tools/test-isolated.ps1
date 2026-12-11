$ErrorActionPreference = 'Stop'

$crate = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$sandbox = Join-Path ([System.IO.Path]::GetTempPath()) ("harbor-task-recurrence-" + [guid]::NewGuid().ToString('N'))
$target = Join-Path $sandbox 'target'

try {
    New-Item -ItemType Directory -Path (Join-Path $sandbox 'crate') -Force | Out-Null
    Copy-Item -LiteralPath (Join-Path $crate 'Cargo.toml') -Destination (Join-Path $sandbox 'crate')
    Copy-Item -LiteralPath (Join-Path $crate 'README.md') -Destination (Join-Path $sandbox 'crate')
    Copy-Item -LiteralPath (Join-Path $crate 'src') -Destination (Join-Path $sandbox 'crate') -Recurse

    $env:CARGO_TARGET_DIR = $target
    & cargo test --offline --manifest-path (Join-Path $sandbox 'crate\Cargo.toml')
    if ($LASTEXITCODE -ne 0) {
        throw "Isolated offline recurrence tests exited with code $LASTEXITCODE"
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
