param(
    [ValidateRange(1, 20)][int]$NativeRounds = 1,
    [switch]$KeepArtifacts
)
$ErrorActionPreference = 'Stop'

$crate = Split-Path -Parent $PSScriptRoot
$temp = [System.IO.Path]::GetFullPath([System.IO.Path]::GetTempPath()).TrimEnd('\','/')
$sandbox = Join-Path $temp ("harbor-music-playback-offline-" + [guid]::NewGuid().ToString('N'))
$copy = Join-Path $sandbox 'crate'
$target = Join-Path $sandbox 'target'

$log = Join-Path $sandbox 'validation.log'
$succeeded = $false
New-Item -ItemType Directory -Path $sandbox -ErrorAction Stop | Out-Null
try {
    New-Item -ItemType Directory -Path $copy -Force | Out-Null
    foreach ($name in @('Cargo.toml', 'README.md', 'src', 'tests')) {
        $source = Join-Path $crate $name
        if (Test-Path -LiteralPath $source) {
            Copy-Item -LiteralPath $source -Destination $copy -Recurse
        }
    }

    $manifest = Join-Path $copy 'Cargo.toml'
    # Standalone only in the temporary copy; the product remains a root member.
    Add-Content -LiteralPath $manifest -Value "`n[workspace]"
    & cargo generate-lockfile --offline --manifest-path $manifest 2>&1 | Tee-Object -FilePath $log
    if ($LASTEXITCODE -ne 0) { throw 'Isolated offline lockfile generation failed' }
    & cargo test --locked --offline --manifest-path $manifest --target-dir $target -- --test-threads=4 --nocapture 2>&1 | Tee-Object -FilePath $log -Append
    if ($LASTEXITCODE -ne 0) {
        throw "Isolated offline music-playback cargo test exited with code $LASTEXITCODE"
    }
    for ($round = 2; $round -le $NativeRounds; $round++) {
        "Native silent-PCM position round $round of $NativeRounds" | Tee-Object -FilePath $log -Append
        & cargo test --locked --offline --manifest-path $manifest --target-dir $target --test windows_self_check -- --nocapture 2>&1 | Tee-Object -FilePath $log -Append
        if ($LASTEXITCODE -ne 0) { throw "Native position round $round failed with code $LASTEXITCODE" }
    }
    $succeeded = $true
}
finally {
    if ($KeepArtifacts -or -not $succeeded) {
        Write-Output "Validation artifacts retained: $sandbox"
    }
    elseif (Test-Path -LiteralPath $sandbox) {
        $item = Get-Item -LiteralPath $sandbox -Force
        if ($item.Parent.FullName -ne $temp -or $item.Name -notmatch '^harbor-music-playback-offline-[0-9a-f]{32}$' -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw 'The test directory changed; leaving it in place.'
        }
        for ($attempt = 0; $attempt -lt 8 -and (Test-Path -LiteralPath $sandbox); $attempt++) {
            try { Remove-Item -LiteralPath $sandbox -Recurse -Force -ErrorAction Stop }
            catch { Start-Sleep -Milliseconds 100 }
        }
    }
}
