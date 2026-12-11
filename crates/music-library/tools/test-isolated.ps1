param()
$ErrorActionPreference = 'Stop'

$crate = Split-Path -Parent $PSScriptRoot
$temp = [System.IO.Path]::GetFullPath([System.IO.Path]::GetTempPath()).TrimEnd('\','/')
$sandbox = Join-Path $temp ("harbor-music-library-offline-" + [guid]::NewGuid().ToString('N'))
$copy = Join-Path $sandbox 'crate'
$target = Join-Path $sandbox 'target'

$hadTarget = Test-Path Env:CARGO_TARGET_DIR
$oldTarget = $env:CARGO_TARGET_DIR
New-Item -ItemType Directory -Path $sandbox -ErrorAction Stop | Out-Null
try {
    New-Item -ItemType Directory -Path $copy -Force | Out-Null
    foreach ($name in @('Cargo.toml', 'README.md', 'src', 'schema', 'tests')) {
        $source = Join-Path $crate $name
        if (Test-Path -LiteralPath $source) {
            Copy-Item -LiteralPath $source -Destination $copy -Recurse
        }
    }

    $env:CARGO_TARGET_DIR = $target
    & cargo test --offline --manifest-path (Join-Path $copy 'Cargo.toml') -- --test-threads=4
    if ($LASTEXITCODE -ne 0) {
        throw "Isolated offline music-library cargo test exited with code $LASTEXITCODE"
    }
}
finally {
    if ($hadTarget) { $env:CARGO_TARGET_DIR = $oldTarget }
    else { Remove-Item Env:CARGO_TARGET_DIR -ErrorAction SilentlyContinue }
    if (Test-Path -LiteralPath $sandbox) {
        $item = Get-Item -LiteralPath $sandbox -Force
        if ($item.Parent.FullName -ne $temp -or $item.Name -notmatch '^harbor-music-library-offline-[0-9a-f]{32}$' -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw 'The test directory changed; leaving it in place.'
        }
        for ($attempt = 0; $attempt -lt 8 -and (Test-Path -LiteralPath $sandbox); $attempt++) {
            try { Remove-Item -LiteralPath $sandbox -Recurse -Force -ErrorAction Stop }
            catch { Start-Sleep -Milliseconds 100 }
        }
    }
}
