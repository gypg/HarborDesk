#requires -Version 5.1
[CmdletBinding()]
param(
    [Parameter(Mandatory, Position=0)][string]$ZipPath,
    [Parameter(Position=1)][ValidatePattern('^[a-fA-F0-9]{64}$')][string]$ExpectedSHA256
)

# Check the HarborDock portable layout in place. Never extract or execute archive entries.
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.IO.Compression

function Read-Note($Entry) {
    if ($Entry.Length -gt 256KB) { throw "Metadata too large: $($Entry.FullName)" }
    $reader = [IO.StreamReader]::new($Entry.Open(), [Text.UTF8Encoding]::new($false, $true))
    try { return $reader.ReadToEnd() } finally { $reader.Dispose() }
}

$guide = (-join [char[]](0x4f7f,0x7528,0x8bf4,0x660e)) + '.md'
$lunarLicense = 'licenses/lunar-javascript-MIT.txt'
$tools = @('tools/user-install/HarborDock-UserInstall.ps1', 'tools/verify-portable.ps1')
$required = @('HarborDock.exe', $guide, 'LICENSE', 'NOTICE.md', 'docs/verification.json',
    'desktop/lume/LICENSE', 'desktop/lume/SOURCE-REVISION.txt', 'desktop/lume/THIRD-PARTY.md',
    'licenses/cargo/INDEX.md', 'licenses/GeoNames-CC-BY-4.0.txt', 'licenses/Lume-THIRD-PARTY.md',
    'licenses/Lume-icons-SOURCES.md', 'licenses/LumeGlass.NOTICE', 'licenses/SOURCE-REVISION.txt',
    'licenses/liquid-glass-studio-MIT.txt', 'licenses/windows-rs-MIT.txt')
$file = [IO.File]::Open((Resolve-Path -LiteralPath $ZipPath).ProviderPath,
    [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::Read)
try {
    if ($file.Length -gt 256MB) { throw 'Not a HarborDock-sized portable ZIP' }
    $zipHash = (Get-FileHash -InputStream $file -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($ExpectedSHA256 -and $zipHash -ne $ExpectedSHA256) { throw 'ZIP SHA-256 mismatch' }
    $file.Position = 0
    $zip = [IO.Compression.ZipArchive]::new($file, [IO.Compression.ZipArchiveMode]::Read, $true)
    try {
        if ($zip.Entries.Count -gt 2048) { throw 'Too many portable ZIP entries' }
        $names = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
        $kinds = [Collections.Generic.Dictionary[string,string]]::new([StringComparer]::OrdinalIgnoreCase)
        $files = [Collections.Generic.Dictionary[string,object]]::new([StringComparer]::Ordinal)
        $packages = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
        $bytes = 0L
        foreach ($e in $zip.Entries) {
            $path = $e.FullName
            $directory = $path.EndsWith('/')
            if ($directory) { $path = $path.Substring(0, $path.Length - 1) }
            if (!$names.Add($path)) { throw "Duplicate ZIP path: $path" }
            $parts = $path.Split([char]'/')
            $prefix = ''
            for ($n=0; $n -lt $parts.Count; $n++) {
                $part = $parts[$n]
                if (!$part -or $part -match '[\\:\x00-\x1f<>"|?*]|[. ]$|^(CON|PRN|AUX|NUL|(?:COM|LPT)[0-9\u00b9\u00b2\u00b3])(?:\.|$)') {
                    throw "Invalid Windows path: $path"
                }
                $prefix = if ($prefix) { "$prefix/$part" } else { $part }
                $kind = if (!$directory -and $n -eq $parts.Count-1) { 'file' } else { 'dir' }
                $canonical = "$kind $prefix"
                if ($kinds.ContainsKey($prefix) -and $kinds[$prefix] -cne $canonical) { throw "Conflicting path: $path" }
                $kinds[$prefix] = $canonical
            }
            $type = ($e.ExternalAttributes -shr 16) -band 0xf000
            if ($type -notin @(0, 0x8000, 0x4000) -or ($e.ExternalAttributes -band 0x400)) { throw "Not a regular entry: $path" }
            if ($directory) { if ($e.Length -ne 0 -or $type -eq 0x8000) { throw "Invalid directory: $path" }; continue }
            if ($e.Length -le 0 -or $e.Length -gt (256MB - $bytes) -or $type -eq 0x4000) { throw "Invalid file size or type: $path" }
            $bytes += $e.Length
            if ($required -cnotcontains $path -and $path -cne $lunarLicense -and $tools -cnotcontains $path) {
                if ($path -cnotmatch '^licenses/cargo/([A-Za-z0-9._+-]+)/(?i:license|copying|notice)(?:[-._][A-Za-z0-9._-]+)?$') { throw "Unexpected file: $path" }
                [void]$packages.Add($Matches[1])
            }
            $files.Add($path, $e)
        }
        foreach ($path in $required) { if (!$files.ContainsKey($path)) { throw "Missing: $path" } }
        $index = Read-Note $files['licenses/cargo/INDEX.md']
        $listed = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
        foreach ($line in $index.Split([char]10)) {
            if (!$line.StartsWith('- ')) { continue }
            if ($line -cnotmatch '^- \[([A-Za-z0-9._+-]+)\]\(\1/\)' -or !$listed.Add($Matches[1])) { throw 'Invalid Cargo license index' }
        }
        if (!$listed.Count -or !$listed.SetEquals($packages)) { throw 'Cargo license files and index differ' }
        $proof = (Read-Note $files['docs/verification.json']) | ConvertFrom-Json
        if ($proof.version -cnotmatch '^HarborDesk Dock \d+\.\d+\.\d+(?:-preview\.\d+)?$' -or $proof.binary_sha256 -notmatch '^[a-f0-9]{64}$') { throw 'Invalid EXE verification record' }
        $v = [regex]::Match($proof.version, '^HarborDesk Dock (\d+\.\d+\.\d+)(?:-preview\.(\d+))?$')
        $coreVersion = [version]$v.Groups[1].Value
        foreach ($path in $tools) {
            if ($files.ContainsKey($path) -ne ($coreVersion.Major -ge 1)) { throw "Installer layout differs from the release: $path" }
        }
        $previewNumber = if ($v.Groups[2].Success) { [int]$v.Groups[2].Value } else { [int]::MaxValue }
        $needsLunar = $coreVersion -gt [version]'0.6.0' -or ($coreVersion -eq [version]'0.6.0' -and $previewNumber -ge 15)
        if ($needsLunar) {
            if (!$files.ContainsKey($lunarLicense)) { throw "Missing: $lunarLicense" }
            $note = (Read-Note $files[$lunarLicense]).Replace("`r`n", "`n")
            $alg = [Security.Cryptography.SHA256]::Create()
            try { $noticeHash = [BitConverter]::ToString($alg.ComputeHash([Text.Encoding]::UTF8.GetBytes($note))).Replace('-', '') } finally { $alg.Dispose() }
            if ($noticeHash -cne 'D9210CAF1844DCF410095CEA464B79800AAD30DBD49DF092076B9F0DDC015404') { throw 'Invalid lunar-javascript license text' }
        } elseif ($files.ContainsKey($lunarLicense)) { throw "Unexpected file for this version: $lunarLicense" }
        $stream = $files['HarborDock.exe'].Open()
        try { $exeHash = (Get-FileHash -InputStream $stream -Algorithm SHA256).Hash.ToLowerInvariant() } finally { $stream.Dispose() }
        if ($exeHash -ne $proof.binary_sha256) { throw 'EXE SHA-256 mismatch' }
        [pscustomobject]@{Version=$proof.version; Files=$files.Count; ZipSHA256=$zipHash; ExeSHA256=$exeHash}
    } finally { $zip.Dispose() }
} finally { $file.Dispose() }
