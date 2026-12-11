param(
    [ValidateRange(0, 600)][int]$NativeProbeSeconds = 0,
    [ValidateRange(1, 100)][int]$WakeRaceRounds = 1,
    [switch]$KeepArtifacts
)
$ErrorActionPreference = 'Stop'

$crate = Split-Path -Parent $PSScriptRoot
$tempRoot = [System.IO.Path]::GetFullPath([System.IO.Path]::GetTempPath()).TrimEnd('\','/')
$sandbox = Join-Path $tempRoot ("harbor-music-transport-offline-" + [guid]::NewGuid().ToString('N'))
$copy = Join-Path $sandbox 'workspace'
$target = Join-Path $sandbox 'target'
$log = Join-Path $sandbox 'validation.log'
$succeeded = $false

try {
    New-Item -ItemType Directory -Path $copy -Force | Out-Null
    Copy-Item -LiteralPath (Join-Path $crate 'Cargo.toml') -Destination $copy
    Copy-Item -LiteralPath (Join-Path $crate 'src') -Destination $copy -Recurse
    Copy-Item -LiteralPath (Join-Path $crate 'examples') -Destination $copy -Recurse
    $manifest = Join-Path $copy 'Cargo.toml'
    & cargo generate-lockfile --offline --manifest-path $manifest 2>&1 | Tee-Object -FilePath $log
    if ($LASTEXITCODE -ne 0) { throw 'Isolated offline lockfile generation failed' }
    & cargo test --locked --offline --manifest-path $manifest --target-dir $target --all-targets -- --nocapture 2>&1 | Tee-Object -FilePath $log -Append
    if ($LASTEXITCODE -ne 0) {
        throw "Isolated offline music-transport cargo test exited with code $LASTEXITCODE"
    }
    for ($round = 2; $round -le $WakeRaceRounds; $round++) {
        "SMTC wake concurrency round $round of $WakeRaceRounds" | Tee-Object -FilePath $log -Append
        & cargo test --locked --offline --manifest-path $manifest --target-dir $target --lib wake::tests -- --test-threads=8 2>&1 | Tee-Object -FilePath $log -Append
        if ($LASTEXITCODE -ne 0) { throw "SMTC wake concurrency round $round failed with code $LASTEXITCODE" }
    }
    & cargo check --locked --offline --manifest-path $manifest --target-dir $target --target x86_64-pc-windows-msvc --all-targets 2>&1 | Tee-Object -FilePath $log -Append
    if ($LASTEXITCODE -ne 0) {
        throw "Isolated offline Windows music-transport check exited with code $LASTEXITCODE"
    }
    if ($NativeProbeSeconds -gt 0) {
        & cargo run --locked --offline --manifest-path $manifest --target-dir $target --example smtc_probe -- --seconds $NativeProbeSeconds 2>&1 | Tee-Object -FilePath $log -Append
        if ($LASTEXITCODE -ne 0) {
            throw "Isolated Windows SMTC probe exited with code $LASTEXITCODE"
        }
    }
    $succeeded = $true
}
finally {
    if ($KeepArtifacts -or -not $succeeded) {
        Write-Output "Validation artifacts retained: $sandbox"
    }
    elseif (Test-Path -LiteralPath $sandbox) {
        $item = Get-Item -LiteralPath $sandbox -Force
        if ($item.Parent.FullName -ne $tempRoot -or $item.Name -notmatch '^harbor-music-transport-offline-[0-9a-f]{32}$' -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw 'The test directory changed; leaving it in place.'
        }
        for ($attempt = 0; $attempt -lt 8 -and (Test-Path -LiteralPath $sandbox); $attempt++) {
            try { Remove-Item -LiteralPath $sandbox -Recurse -Force -ErrorAction Stop }
            catch { Start-Sleep -Milliseconds 100 }
        }
    }
}
