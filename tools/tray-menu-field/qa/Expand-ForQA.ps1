#requires -Version 5.1
param([Parameter(Mandatory=$true)][string]$Archive, [Parameter(Mandatory=$true)][string]$Destination)
$ErrorActionPreference = 'Stop'
if ([IO.Directory]::Exists($Destination) -or [IO.File]::Exists($Destination)) { exit 3 }
Add-Type -AssemblyName System.IO.Compression.FileSystem
# The two-argument overload exists in both .NET Framework and modern .NET.
# Do not import a PowerShell 7 Archive module into Windows PowerShell 5.1.
[IO.Compression.ZipFile]::ExtractToDirectory($Archive, $Destination)
exit 0
