#requires -Version 5.1
[CmdletBinding()]
param([Parameter(Mandatory=$true)][string]$OutputZip)
$ErrorActionPreference='Stop'
$temporary=$null
try {
    Import-Module (Join-Path $PSScriptRoot 'FieldSheet.psm1') -Force
    $module=Get-Module FieldSheet
    $output=& $module { param($p) Resolve-FSPath $p } $OutputZip
    if ([IO.File]::Exists($output) -or [IO.Directory]::Exists($output)) { throw 'FIELD_OUTPUT_EXISTS' }
    if (-not [IO.Directory]::Exists([IO.Path]::GetDirectoryName($output))) { throw 'FIELD_OUTPUT_PARENT' }
    Add-Type -AssemblyName System.IO.Compression
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $names=@('FieldSheet.ps1','FieldSheet.psm1','FieldSheet.Native.cs','README.md','candidates.json','Test-FieldSheet.ps1','Pack-FieldSheet.ps1')
    if ([IO.File]::Exists((Join-Path $PSScriptRoot 'VALIDATION.json'))) {$names+=@('VALIDATION.json')}
    foreach ($name in $names) {
        $memberPath=& $module {param($p) Resolve-FSPath $p} (Join-Path $PSScriptRoot $name)
        if (-not [IO.File]::Exists($memberPath)) {throw 'FIELD_PACK_MEMBER'}
    }
    $temporary=[IO.Path]::Combine([IO.Path]::GetDirectoryName($output),'.field-sheet-pack-'+[Guid]::NewGuid().ToString('N')+'.tmp')
    $stream=New-Object IO.FileStream($temporary,[IO.FileMode]::CreateNew,[IO.FileAccess]::ReadWrite,[IO.FileShare]::None)
    try {
        $zip=New-Object IO.Compression.ZipArchive($stream,[IO.Compression.ZipArchiveMode]::Create,$true)
        try {
            foreach ($name in $names) {
                $entry=$zip.CreateEntry('field-sheet-ps/'+$name,[IO.Compression.CompressionLevel]::Optimal)
                $entry.LastWriteTime=New-Object DateTimeOffset(2026,12,12,0,0,0,[TimeSpan]::Zero)
                $dest=$entry.Open()
                try { $source=[IO.File]::OpenRead((Join-Path $PSScriptRoot $name)); try { $source.CopyTo($dest) } finally { $source.Dispose() } }
                finally { $dest.Dispose() }
            }
        } finally { $zip.Dispose() }
    } finally { $stream.Dispose() }
    [IO.File]::Move($temporary,$output)
    $check=[IO.File]::OpenRead($output); $algorithm=[Security.Cryptography.SHA256]::Create()
    try { $sha=[BitConverter]::ToString($algorithm.ComputeHash($check)).Replace('-','').ToLowerInvariant() }
    finally {$algorithm.Dispose();$check.Dispose()}
    [Console]::WriteLine((ConvertTo-Json -Depth 5 -InputObject ([ordered]@{format='HarborDock.field-sheet-tool-zip.v1';sha256=$sha;bytes=([IO.FileInfo]$output).Length;members=$names;python_required=$false})))
} catch {
    if ($temporary -and [IO.File]::Exists($temporary)) {[IO.File]::Delete($temporary)}
    [Console]::Error.WriteLine('FIELD_PACK_FAILED：请核对全新输出位置和完整工具目录。'); exit 1
}
