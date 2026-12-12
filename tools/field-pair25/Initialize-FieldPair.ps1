#requires -Version 5.1
[CmdletBinding()]
param([Parameter(Mandatory, Position=0)][string]$TrialDirectory)
Set-StrictMode -Version 3
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.IO.Compression

function NoLinks([string]$Path) {
    for ($p = [IO.Path]::GetFullPath($Path); $p; $p = [IO.Path]::GetDirectoryName($p)) {
        try { $a = [IO.File]::GetAttributes($p) } catch [IO.FileNotFoundException] { continue } catch [IO.DirectoryNotFoundException] { continue }
        if ($a -band [IO.FileAttributes]::ReparsePoint) { throw 'reparse_point_in_input_or_destination' }
    }
}
function ChildOf([string]$Child,[string]$Parent) {
    return $Child.Equals($Parent,[StringComparison]::OrdinalIgnoreCase) -or $Child.StartsWith($Parent.TrimEnd('\')+'\',[StringComparison]::OrdinalIgnoreCase)
}
function ShaStream($Stream) {
    $h=[Security.Cryptography.SHA256]::Create()
    try { return [BitConverter]::ToString($h.ComputeHash($Stream)).Replace('-','').ToLowerInvariant() } finally { $h.Dispose() }
}
function ShaFile([string]$Path) {
    $s=[IO.File]::Open($Path,[IO.FileMode]::Open,[IO.FileAccess]::Read,[IO.FileShare]::Read)
    try { return ShaStream $s } finally { $s.Dispose() }
}
function SafeName([string]$Name) {
    if (!$Name -or $Name -match '[\\:\x00-\x1f"<>?|*]' -or $Name.StartsWith('/')) { throw 'invalid_package_entry_name' }
    foreach ($part in $Name.TrimEnd('/').Split('/')) {
        if (!$part -or $part -in @('.','..') -or $part.EndsWith(' ') -or $part.EndsWith('.') -or $part -match '^(CON|PRN|AUX|NUL|CLOCK\$|COM[1-9]|LPT[1-9])(\.|$)') { throw 'invalid_package_entry_component' }
    }
}
$root = [IO.Path]::GetFullPath($PSScriptRoot)
$trial = [IO.Path]::GetFullPath([IO.Path]::Combine((Get-Location).ProviderPath,$TrialDirectory)).TrimEnd('\')
if ($trial -notmatch '^[A-Za-z]:\\.+' -or $trial.Substring(2).Contains(':') -or (ChildOf $trial $root) -or (ChildOf $root $trial)) { throw 'choose_separate_local_trial_directory' }
NoLinks $root; NoLinks $trial
$parent = [IO.Path]::GetDirectoryName($trial)
if (![IO.Directory]::Exists($parent) -or (Test-Path -LiteralPath $trial)) { throw 'trial_must_be_new_under_an_existing_parent' }
$manifest = [IO.File]::ReadAllText((Join-Path $root 'kit-manifest.json'),[Text.Encoding]::UTF8) | ConvertFrom-Json
if ($manifest.format -cne 'HarborDock.field-pair.24-25.v1') { throw 'wrong_kit_manifest' }
$pins = @{
    '24'=@('ff2a1e0e3dcecf135faa8d0c2443cb106d0d87cad45c6022f392c2c936f22939','1f4bcd61e281b81b855dd543a1acf3cd17e8ae1fd864ee14ab9f1a3f031b1997','c0e0665e640337b65a168e17ec02b6f7fb43ed617b120f31a31c2468bdb598a1')
    '25'=@('094c986517bd4ef88333efee556071a166033c68e04045579f26d4970c6e7068','746292a51d427bc8cd013c5046b9b2b690d6c4a108d5642ac832a86045694630','f5e777f8c582e6db3236fc5af117a5a0f0c545c53212dbe76dfd6915ce5ea773')
}
foreach ($entry in $manifest.files.PSObject.Properties) {
    SafeName $entry.Name
    $p = Join-Path $root $entry.Name; NoLinks $p
    if (![IO.File]::Exists($p) -or (ShaFile $p) -ine $entry.Value) { throw 'kit_file_integrity_failure' }
}
# Make a new uniquely named sibling. Move only this owned directory to the
# intended destination after both EXEs and the blank records have been checked.
$stage = Join-Path $parent ('HarborFieldStage-' + [guid]::NewGuid().ToString('N'))
if ((Test-Path -LiteralPath $stage) -or (ChildOf $stage $root)) { throw 'staging_collision' }
[void][IO.Directory]::CreateDirectory($stage)
foreach ($v in @('24','25')) {
    $prefix="packages/HarborDock-0.6.0-preview.$v"
    $src=Join-Path $root ($prefix+'-source-candidate.zip'); $zip=Join-Path $root ($prefix+'-windows-x64-candidate.zip')
    if ((ShaFile $src) -ine $pins[$v][1]) { throw 'wrong_source_zip' }
    $dest=Join-Path $stage $v; [void][IO.Directory]::CreateDirectory($dest)
    $stream=[IO.File]::Open($zip,[IO.FileMode]::Open,[IO.FileAccess]::Read,[IO.FileShare]::Read)
    try {
        if ((ShaStream $stream) -cne $pins[$v][0]) { throw 'wrong_portable_zip' }
        $stream.Position=0; $archive=[IO.Compression.ZipArchive]::new($stream,[IO.Compression.ZipArchiveMode]::Read,$true)
        try {
            foreach ($member in $archive.Entries) {
                SafeName $member.FullName
                $path=[IO.Path]::GetFullPath((Join-Path $dest $member.FullName)); NoLinks $path
                if (!(ChildOf $path $dest) -or $path -ieq $dest) { throw 'entry_outside_owned_directory' }
                if ($member.FullName.EndsWith('/')) { [void][IO.Directory]::CreateDirectory($path); continue }
                [void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($path))
                $part=$member.Open()
                try { $file=[IO.File]::Open($path,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
                    try { $part.CopyTo($file) } finally { $file.Dispose() }
                } finally { $part.Dispose() }
            }
        } finally { $archive.Dispose() }
    } finally { $stream.Dispose() }
    if ((ShaFile (Join-Path $dest 'HarborDock.exe')) -ine $pins[$v][2]) { throw 'wrong_extracted_executable' }
    [IO.File]::Copy((Join-Path $root "sheets/field-sheet-$v.json"),(Join-Path $stage "field-sheet-$v.json"),$false)
}
foreach ($name in @('home','local','roaming','common','temp')) { [void][IO.Directory]::CreateDirectory((Join-Path $stage "profile/$name")) }
NoLinks $stage; NoLinks $trial
if ([IO.Path]::GetDirectoryName([IO.Path]::GetFullPath($stage)) -ine $parent -or [IO.Path]::GetFileName($stage) -cnotmatch '^HarborFieldStage-[a-f0-9]{32}$') { throw 'unexpected_stage_location' }
[IO.Directory]::Move($stage,$trial)
Write-Output 'PAIR_READY: .24 and .25 extracted; six field observations remain not_tested.'
