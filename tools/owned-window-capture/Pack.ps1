#requires -Version 5.1
[CmdletBinding()]
param([Parameter(Mandatory=$true)][string]$BuildDirectory,
      [Parameter(Mandatory=$true)][string]$ValidationReport,
      [Parameter(Mandatory=$true)][string]$OutputZip)
$ErrorActionPreference='Stop'
function Hash-File([string]$Path) {
    $s=[IO.File]::OpenRead($Path);$a=[Security.Cryptography.SHA256]::Create()
    try {[BitConverter]::ToString($a.ComputeHash($s)).Replace('-','').ToLowerInvariant()} finally {$a.Dispose();$s.Dispose()}
}
$out=[IO.Path]::GetFullPath($OutputZip)
if(Test-Path -LiteralPath $out) {throw 'new_output_zip_required'}
$proof=Get-Content -LiteralPath (Join-Path $BuildDirectory 'build.json') -Raw | ConvertFrom-Json
$exe=Join-Path $BuildDirectory 'capture.exe'
if((Hash-File $exe) -ne $proof.exe_sha256) {throw 'exe_hash_mismatch'}
foreach($property in $proof.source_sha256.PSObject.Properties) {
    if((Hash-File (Join-Path $PSScriptRoot $property.Name)) -ne $property.Value) {throw 'source_differs_from_build'}
}
$files=[ordered]@{}
foreach($name in @('capture.cpp','marker.hpp','marker_tests.cpp','target.hpp','wgc.hpp','Build.ps1','Run.ps1','Review.ps1','Test-Review.ps1','Audit.ps1','Pack.ps1','README.md')) {$files[$name]=Join-Path $PSScriptRoot $name}
$files['VALIDATION.json']=[IO.Path]::GetFullPath($ValidationReport)
$files['bin/capture.exe']=$exe;$files['bin/build.json']=Join-Path $BuildDirectory 'build.json'
$files['bin/marker-tests.json']=Join-Path $BuildDirectory 'marker-tests.json'
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem
$temp=Join-Path ([IO.Path]::GetDirectoryName($out)) ('.owned-capture-'+[Guid]::NewGuid().ToString('N')+'.tmp')
try {
    $s=[IO.File]::Open($temp,[IO.FileMode]::CreateNew,[IO.FileAccess]::ReadWrite,[IO.FileShare]::None)
    try {
        $zip=New-Object IO.Compression.ZipArchive($s,[IO.Compression.ZipArchiveMode]::Create,$true)
        try {
            foreach($name in $files.Keys) {
                $entry=$zip.CreateEntry('owned-window-capture/'+$name,[IO.Compression.CompressionLevel]::Optimal)
                $entry.LastWriteTime=New-Object DateTimeOffset(2026,12,12,0,0,0,[TimeSpan]::Zero)
                $dest=$entry.Open();try {$src=[IO.File]::OpenRead($files[$name]);try {$src.CopyTo($dest)}finally{$src.Dispose()}}finally{$dest.Dispose()}
            }
        } finally {$zip.Dispose()}
        $s.Flush($true)
    } finally {$s.Dispose()}
    [IO.File]::Move($temp,$out)
} finally {if([IO.File]::Exists($temp)) {[IO.File]::Delete($temp)}}
[ordered]@{schema=1;sha256=(Hash-File $out);bytes=([IO.FileInfo]$out).Length;members=@($files.Keys);exe_sha256=$proof.exe_sha256}|ConvertTo-Json -Depth 5
