#requires -Version 5.1
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.IO.Compression
$check = Join-Path $PSScriptRoot 'verify-portable.ps1'
$dir = [IO.Directory]::CreateDirectory((Join-Path ([IO.Path]::GetTempPath()) ('HarborZip-' + [guid]::NewGuid())))
$guide = (-join [char[]](0x4f7f,0x7528,0x8bf4,0x660e)) + '.md'
$body = [Text.Encoding]::ASCII.GetBytes('A test file that cannot run')
$alg = [Security.Cryptography.SHA256]::Create()
try { $hash = [BitConverter]::ToString($alg.ComputeHash($body)).Replace('-','').ToLowerInvariant() } finally { $alg.Dispose() }

function Put($Zip, [string]$Name, [byte[]]$Data) {
    $out = $Zip.CreateEntry($Name).Open()
    try { $out.Write($Data, 0, $Data.Length) } finally { $out.Dispose() }
}
function Fixture([string]$Case) {
    # Deliberately use arbitrary filenames: integrity does not depend on the name of the ZIP.
    $path = Join-Path $dir.FullName "$Case.zip"
    $file = [IO.File]::Open($path, [IO.FileMode]::CreateNew)
    try {
        $z = [IO.Compression.ZipArchive]::new($file, [IO.Compression.ZipArchiveMode]::Create, $true)
        try {
            $notes = @($guide, 'LICENSE', 'NOTICE.md', 'desktop/lume/LICENSE', 'desktop/lume/THIRD-PARTY.md',
                'desktop/lume/SOURCE-REVISION.txt', 'licenses/GeoNames-CC-BY-4.0.txt', 'licenses/Lume-THIRD-PARTY.md',
                'licenses/Lume-icons-SOURCES.md', 'licenses/LumeGlass.NOTICE', 'licenses/SOURCE-REVISION.txt',
                'licenses/liquid-glass-studio-MIT.txt', 'licenses/windows-rs-MIT.txt', 'licenses/cargo/demo-1.0/LICENSE')
            foreach ($note in $notes) {
                if ($Case -eq 'missing' -and $note -eq 'LICENSE') { continue }
                if ($Case -eq 'missing-cargo' -and $note -eq 'licenses/cargo/demo-1.0/LICENSE') { continue }
                Put $z $note $body
            }
            Put $z 'licenses/cargo/INDEX.md' ([Text.Encoding]::UTF8.GetBytes('- [demo-1.0](demo-1.0/) - MIT'))
            $almanac = $Case -in @('good-almanac','missing-almanac','bad-almanac')
            if ($Case -in @('good-almanac','early-almanac')) {
                Put $z 'licenses/lunar-javascript-MIT.txt' ([IO.File]::ReadAllBytes((Join-Path $PSScriptRoot '../licenses/lunar-javascript-MIT.txt')))
            } elseif ($Case -eq 'bad-almanac') { Put $z 'licenses/lunar-javascript-MIT.txt' $body }
            $preview = if ($almanac) { 15 } else { 7 }
            $record = @{version="HarborDesk Dock 0.6.0-preview.$preview"; binary_sha256=$hash} | ConvertTo-Json -Compress
            Put $z 'docs/verification.json' ([Text.Encoding]::UTF8.GetBytes($record))
            if ($Case -eq 'bad-exe') { Put $z 'HarborDock.exe' ([byte[]]@(0)) } else { Put $z 'HarborDock.exe' $body }
            switch ($Case) {
                'parent'   { Put $z 'licenses/../extra.txt' $body }
                'alias'    { Put $z 'harbordock.EXE' $body }
                'conflict' { [void]$z.CreateEntry('LICENSE/') }
                'extra'    { Put $z 'another.exe' $body }
            }
        } finally { $z.Dispose() }
    } finally { $file.Dispose() }
    return $path
}
try {
    $ok = Fixture 'good'
    $zipHash = (Get-FileHash -Algorithm SHA256 -LiteralPath $ok).Hash
    $result = & $check $ok $zipHash
    if ($result.Files -ne 17 -or $result.ExeSHA256 -ne $hash -or $result.ZipSHA256 -ne $zipHash) { throw 'Valid package failed' }
    $goodAlmanac = Fixture 'good-almanac'
    $new = & $check $goodAlmanac
    if ($new.Files -ne 18 -or $new.Version -ne 'HarborDesk Dock 0.6.0-preview.15') { throw 'Valid almanac package failed' }
    $reasons = [ordered]@{missing='Missing: LICENSE'; 'missing-cargo'='Cargo license files'; 'bad-exe'='EXE SHA-256';
        parent='Invalid Windows path'; alias='Duplicate ZIP path'; conflict='Duplicate ZIP path'; extra='Unexpected file'; 'bad-zip-hash'='ZIP SHA-256';
        'early-almanac'='Unexpected file for this version'; 'missing-almanac'='Missing: licenses/lunar-javascript-MIT.txt'; 'bad-almanac'='Invalid lunar-javascript license text'}
    foreach ($case in $reasons.Keys) {
        if ($case -ne 'bad-zip-hash') { $bad = Fixture $case }
        $message = $null
        try {
            if ($case -eq 'bad-zip-hash') { & $check $ok ('f'*64) | Out-Null }
            else { & $check $bad | Out-Null }
        } catch { $message = $_.Exception.Message }
        if (!$message -or !$message.StartsWith($reasons[$case])) { throw "Wrong result for $case : $message" }
        Write-Output "PASS $case : $message"
    }
    Write-Output 'PASS 2 valid packages, 11 rejected fixtures'
} finally {
    foreach ($f in $dir.GetFiles()) { $f.Delete() }
    $dir.Delete($false)
}
