#requires -Version 5.1
[CmdletBinding()]
param(
    [Parameter(Mandatory, Position=0)]
    [ValidateSet('Install', 'Upgrade', 'Rollback', 'Uninstall', 'Launch', 'Status')]
    [string]$Action,

    [Parameter(Position=1)]
    [string]$ZipPath,

    [Parameter(Position=2)]
    [ValidatePattern('^[a-fA-F0-9]{64}$')]
    [string]$ExpectedSHA256,

    [switch]$VersionOnly
)

Set-StrictMode -Version 3.0
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Security
Add-Type -AssemblyName System.IO.Compression
Add-Type -TypeDefinition @'
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;

public static class HarborDockAtomicStateFile {
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true, EntryPoint = "MoveFileExW")]
    private static extern bool MoveFileExW(string existingName, string newName, int flags);

    public static void Replace(string existingName, string newName) {
        const int MOVEFILE_REPLACE_EXISTING = 0x1;
        const int MOVEFILE_WRITE_THROUGH = 0x8;
        if (!MoveFileExW(existingName, newName, MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH))
            throw new Win32Exception(Marshal.GetLastWin32Error());
    }
}
'@
$script:SchemaVersion = 1
$script:Entropy = [Text.Encoding]::UTF8.GetBytes('HarborDock.UserInstall.state.v1')
$script:VersionPattern = '^\d+\.\d+\.\d+-preview\.\d+$'

function Get-Sha256([string]$Path) {
    return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

function Get-PathAttributes([string]$Path) {
    try { return [IO.File]::GetAttributes($Path) }
    catch [IO.FileNotFoundException] { return $null }
    catch [IO.DirectoryNotFoundException] { return $null }
}

function Assert-NotReparsePoint([string]$Path, [string]$Description) {
    # GetAttributes also sees dangling junctions, unlike Test-Path on some hosts.
    $current = [IO.Path]::GetFullPath($Path)
    while ($current) {
        $attributes = Get-PathAttributes $current
        if ($null -ne $attributes -and ($attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
            throw "$Description is a reparse point or has a reparse-point ancestor"
        }
        $current = [IO.Path]::GetDirectoryName($current)
    }
}

function Assert-DirectoryOrMissing([string]$Path, [string]$Description) {
    Assert-NotReparsePoint $Path $Description
    if ((Test-Path -LiteralPath $Path) -and -not (Get-Item -LiteralPath $Path -Force).PSIsContainer) {
        throw "$Description is not a directory"
    }
}

function Get-InstallLocations {
    if ([Environment]::OSVersion.Platform -ne [PlatformID]::Win32NT) {
        throw 'The per-user installer requires Windows'
    }
    if ([string]::IsNullOrWhiteSpace($env:LOCALAPPDATA) -or $env:LOCALAPPDATA -notmatch '^[A-Za-z]:[\\/]') {
        throw 'LOCALAPPDATA must be an absolute local-drive per-user path'
    }
    $local = [IO.Path]::GetFullPath($env:LOCALAPPDATA).TrimEnd('\')
    if ($local.Length -le 3 -or $local.Substring(2) -match ':') { throw 'LOCALAPPDATA is not a per-user directory' }
    Assert-NotReparsePoint $local 'LOCALAPPDATA'
    if (-not (Test-Path -LiteralPath $local -PathType Container)) {
        throw 'LOCALAPPDATA directory does not exist'
    }
    $programs = Join-Path $local 'Programs'
    $root = Join-Path $programs 'HarborDock'
    Assert-DirectoryOrMissing $programs 'Programs directory'
    Assert-DirectoryOrMissing $root 'HarborDock install directory'
    return [pscustomobject]@{
        Local = $local
        Programs = $programs
        Root = $root
        Versions = Join-Path $root 'versions'
        State = Join-Path $root 'state.bin'
    }
}

function Get-PathDigest([string]$Path) {
    $bytes = [Text.Encoding]::UTF8.GetBytes($Path.ToUpperInvariant())
    $algorithm = [Security.Cryptography.SHA256]::Create()
    try { return [BitConverter]::ToString($algorithm.ComputeHash($bytes)).Replace('-', '').ToLowerInvariant() }
    finally { $algorithm.Dispose() }
}

function Enter-InstallMutex([string]$LocalPath) {
    $name = 'Local\HarborDock.UserInstall.' + (Get-PathDigest $LocalPath).Substring(0, 24)
    $mutex = [Threading.Mutex]::new($false, $name)
    $acquired = $false
    try { $acquired = $mutex.WaitOne(0) }
    catch [Threading.AbandonedMutexException] { $acquired = $true }
    if (-not $acquired) {
        $mutex.Dispose()
        throw 'Another HarborDock install operation is in progress for this user'
    }
    return $mutex
}

function Protect-State($State) {
    $json = ConvertTo-Json -InputObject $State -Depth 20 -Compress
    $plain = [Text.Encoding]::UTF8.GetBytes($json)
    return [Security.Cryptography.ProtectedData]::Protect(
        $plain,
        $script:Entropy,
        [Security.Cryptography.DataProtectionScope]::CurrentUser
    )
}

function Assert-Fields($Object, [string[]]$Names, [string]$Description) {
    if ($null -eq $Object -or $Object -isnot [pscustomobject]) { throw "$Description is not an object" }
    $actual = @($Object.PSObject.Properties.Name)
    if ($actual.Count -ne $Names.Count) { throw "$Description has unknown or missing fields" }
    foreach ($name in $Names) {
        if ($actual -cnotcontains $name) { throw "$Description has unknown or missing fields" }
    }
}

function Read-State([string]$StatePath) {
    Assert-NotReparsePoint $StatePath 'Install state'
    if (-not (Test-Path -LiteralPath $StatePath -PathType Leaf)) {
        throw 'Install directory has no valid HarborDock ownership state; refusing takeover'
    }
    $file = Get-Item -LiteralPath $StatePath -Force
    if ($file.Length -lt 32 -or $file.Length -gt 4MB) {
        throw 'Install ownership state has an invalid size'
    }
    try {
        $protected = [IO.File]::ReadAllBytes($StatePath)
        $plain = [Security.Cryptography.ProtectedData]::Unprotect(
            $protected,
            $script:Entropy,
            [Security.Cryptography.DataProtectionScope]::CurrentUser
        )
        $json = [Text.UTF8Encoding]::new($false, $true).GetString($plain)
        $state = ConvertFrom-Json -InputObject $json -ErrorAction Stop
    } catch {
        throw 'Install ownership state is corrupt or belongs to another user'
    }
    Assert-Fields $state @('Schema', 'InstallId', 'RootDigest', 'ActiveVersion', 'Versions', 'History') 'Install ownership state'
    $installId = [guid]::Empty
    if (($state.Schema -isnot [int] -and $state.Schema -isnot [long]) -or $state.Schema -ne $script:SchemaVersion -or
        -not [guid]::TryParse([string]$state.InstallId, [ref]$installId) -or $installId -eq [guid]::Empty) {
        throw 'Install ownership state has an unsupported schema'
    }
    if ($state.Versions -isnot [array] -or $state.History -isnot [array] -or @($state.History).Count -gt 50 -or
        $state.ActiveVersion -isnot [string]) {
        throw 'Install ownership state is incomplete'
    }
    if ($state.RootDigest -cne (Get-PathDigest (Split-Path -Parent $StatePath))) {
        throw 'Install ownership state belongs to a different install directory'
    }
    return $state
}

function Write-State([string]$StatePath, $State) {
    $parent = Split-Path -Parent $StatePath
    Assert-NotReparsePoint $parent 'Install directory'
    Assert-NotReparsePoint $StatePath 'Install state'
    $temp = $StatePath + '.tmp-' + [guid]::NewGuid().ToString('N')
    $bytes = Protect-State $State
    $stream = $null
    try {
        $stream = [IO.File]::Open($temp, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
        $stream.Write($bytes, 0, $bytes.Length)
        $stream.Flush($true)
        $stream.Dispose()
        $stream = $null
        if (Test-Path -LiteralPath $StatePath) {
            [HarborDockAtomicStateFile]::Replace($temp, $StatePath)
        } else {
            [IO.File]::Move($temp, $StatePath)
        }
    } finally {
        if ($null -ne $stream) { $stream.Dispose() }
        if (Test-Path -LiteralPath $temp) { [IO.File]::Delete($temp) }
    }
}

function Get-TreeSnapshot([string]$Directory) {
    Assert-NotReparsePoint $Directory 'Installed version directory'
    if (-not (Test-Path -LiteralPath $Directory -PathType Container)) {
        throw 'An installed version directory is missing'
    }
    $base = [IO.Path]::GetFullPath($Directory).TrimEnd('\')
    $pending = [Collections.Generic.Stack[string]]::new()
    $entries = [Collections.Generic.List[object]]::new()
    $names = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    $pending.Push($base)
    while ($pending.Count -gt 0) {
        $current = $pending.Pop()
        Assert-NotReparsePoint $current 'Installed directory'
        foreach ($item in (Get-ChildItem -LiteralPath $current -Force)) {
            Assert-NotReparsePoint $item.FullName 'Installed file or directory'
            $relative = $item.FullName.Substring($base.Length).TrimStart('\').Replace('\', '/')
            if ([string]::IsNullOrWhiteSpace($relative) -or -not $names.Add($relative)) {
                throw 'Installed tree contains an aliased path'
            }
            if ($item.PSIsContainer) {
                $entries.Add([pscustomobject]@{ Path = $relative; Kind = 'Directory'; SHA256 = '' })
                $pending.Push($item.FullName)
            } else {
                $entries.Add([pscustomobject]@{ Path = $relative; Kind = 'File'; SHA256 = (Get-Sha256 $item.FullName) })
            }
        }
    }
    return $entries.ToArray()
}

function Assert-VersionMatches($Record, [string]$Directory) {
    $actual = @(Get-TreeSnapshot $Directory)
    $expected = @($Record.Entries)
    if ($actual.Count -ne $expected.Count) { throw 'Installed version contents differ from the protected manifest' }
    $map = [Collections.Generic.Dictionary[string,object]]::new([StringComparer]::OrdinalIgnoreCase)
    foreach ($entry in $actual) { $map.Add([string]$entry.Path, $entry) }
    foreach ($entry in $expected) {
        Assert-Fields $entry @('Path', 'Kind', 'SHA256') 'Installed manifest entry'
        $key = [string]$entry.Path
        if (-not $map.ContainsKey($key)) { throw 'Installed version contents differ from the protected manifest' }
        $seen = $map[$key]
        if ($seen.Kind -cne [string]$entry.Kind -or $seen.SHA256 -cne [string]$entry.SHA256) {
            throw 'Installed version contents differ from the protected manifest'
        }
        [void]$map.Remove($key)
    }
    if ($map.Count -ne 0) { throw 'Installed version manifest has duplicate paths' }
    $exe = @($expected | Where-Object { $_.Path -ceq 'HarborDock.exe' -and $_.Kind -ceq 'File' })
    if ($exe.Count -ne 1 -or $exe[0].SHA256 -cne $Record.ExeSHA256) {
        throw 'Installed EXE hash differs from the protected package hash'
    }
}

function Assert-OwnedRoot($Locations) {
    Assert-DirectoryOrMissing $Locations.Root 'HarborDock install directory'
    if (-not (Test-Path -LiteralPath $Locations.Root -PathType Container)) { return $null }
    if (-not (Test-Path -LiteralPath $Locations.State -PathType Leaf)) {
        throw 'Install directory has no valid HarborDock ownership state; refusing takeover'
    }
    $state = Read-State $Locations.State
    Assert-DirectoryOrMissing $Locations.Versions 'Installed versions directory'
    if (-not (Test-Path -LiteralPath $Locations.Versions -PathType Container)) {
        throw 'Owned install is missing its versions directory'
    }
    $rootNames = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    foreach ($item in (Get-ChildItem -LiteralPath $Locations.Root -Force)) {
        Assert-NotReparsePoint $item.FullName 'Install entry'
        [void]$rootNames.Add($item.Name)
    }
    if ($rootNames.Count -ne 2 -or -not $rootNames.Contains('state.bin') -or -not $rootNames.Contains('versions')) {
        throw 'Install directory contains unowned or unexpected entries'
    }

    $records = @($state.Versions)
    $seenVersions = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    foreach ($record in $records) {
        Assert-Fields $record @('Version', 'ZipSHA256', 'ExeSHA256', 'Entries') 'Installed version record'
        $version = [string]$record.Version
        if ($version -notmatch $script:VersionPattern -or -not $seenVersions.Add($version)) {
            throw 'Install state contains an invalid or duplicate version'
        }
        if ($record.ZipSHA256 -cnotmatch '^[a-f0-9]{64}$' -or $record.ExeSHA256 -cnotmatch '^[a-f0-9]{64}$' -or
            $record.Entries -isnot [array] -or $record.Entries.Count -eq 0) {
            throw 'Install state contains invalid package hashes'
        }
        $versionDir = Join-Path $Locations.Versions $version
        Assert-DirectoryOrMissing $versionDir 'Installed version directory'
        Assert-VersionMatches $record $versionDir
    }
    $installedNames = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    foreach ($item in (Get-ChildItem -LiteralPath $Locations.Versions -Force)) {
        Assert-NotReparsePoint $item.FullName 'Installed version entry'
        if (-not $item.PSIsContainer -or -not $seenVersions.Contains($item.Name)) {
            throw 'Versions directory contains an unowned entry'
        }
        [void]$installedNames.Add($item.Name)
    }
    if ($installedNames.Count -ne $seenVersions.Count) { throw 'An owned version directory is missing' }

    $active = [string]$state.ActiveVersion
    if (-not $active -or -not $seenVersions.Contains($active)) { throw 'Active version is not owned by this install' }
    foreach ($prior in @($state.History)) {
        if (-not $seenVersions.Contains([string]$prior)) { throw 'Install history references a missing version' }
    }
    return $state
}

function Get-VerifiedPackage([string]$PackagePath, [string]$ExpectedHash) {
    if ([string]::IsNullOrWhiteSpace($PackagePath) -or [string]::IsNullOrWhiteSpace($ExpectedHash)) {
        throw 'Install and Upgrade require a portable ZIP and its expected SHA-256'
    }
    $zip = (Resolve-Path -LiteralPath $PackagePath).ProviderPath
    Assert-NotReparsePoint $zip 'Portable ZIP'
    $verifier = Join-Path (Split-Path -Parent $PSScriptRoot) 'verify-portable.ps1'
    if (-not (Test-Path -LiteralPath $verifier -PathType Leaf)) { throw 'Portable archive verifier is missing' }
    $result = @(& $verifier $zip $ExpectedHash)
    if ($result.Count -ne 1 -or $null -eq $result[0].Version -or $null -eq $result[0].ExeSHA256) {
        throw 'Portable archive verifier returned an invalid result'
    }
    $version = ([regex]::Match([string]$result[0].Version, '^HarborDesk Dock (.+)$')).Groups[1].Value
    if ($version -notmatch $script:VersionPattern) { throw 'Portable archive version is invalid' }
    if ([string]$result[0].ZipSHA256 -ine $ExpectedHash -or [string]$result[0].ExeSHA256 -notmatch '^[a-f0-9]{64}$') {
        throw 'Portable archive verifier returned inconsistent hashes'
    }
    return [pscustomobject]@{
        Path = $zip
        Version = $version
        ZipSHA256 = ([string]$result[0].ZipSHA256).ToLowerInvariant()
        ExeSHA256 = ([string]$result[0].ExeSHA256).ToLowerInvariant()
        Title = [string]$result[0].Version
    }
}

function Open-VerifiedArchive([string]$PackagePath, [string]$ExpectedHash) {
    $stream = [IO.File]::Open($PackagePath, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::Read)
    try {
        $algorithm = [Security.Cryptography.SHA256]::Create()
        try { $actualHash = [BitConverter]::ToString($algorithm.ComputeHash($stream)).Replace('-', '').ToLowerInvariant() }
        finally { $algorithm.Dispose() }
        if ($actualHash -cne $ExpectedHash.ToLowerInvariant()) { throw 'Portable ZIP changed after verification' }
        $stream.Position = 0
        $archive = [IO.Compression.ZipArchive]::new($stream, [IO.Compression.ZipArchiveMode]::Read, $true)
        return [pscustomobject]@{ Stream = $stream; Archive = $archive }
    } catch {
        $stream.Dispose()
        throw
    }
}

function Get-ValidatedZipEntries($Archive) {
    $names = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    $kinds = [Collections.Generic.Dictionary[string,string]]::new([StringComparer]::OrdinalIgnoreCase)
    $entries = [Collections.Generic.List[object]]::new()
    foreach ($entry in $Archive.Entries) {
        $path = [string]$entry.FullName
        $directory = $path.EndsWith('/')
        if ($directory) { $path = $path.Substring(0, $path.Length - 1) }
        if ([string]::IsNullOrWhiteSpace($path) -or -not $names.Add($path)) { throw 'Portable ZIP has duplicate or empty paths' }
        $parts = $path.Split([char]'/')
        $prefix = ''
        for ($index = 0; $index -lt $parts.Count; $index++) {
            $part = $parts[$index]
            if (-not $part -or $part -in @('.', '..') -or
                $part -match '[\\:\x00-\x1f<>"|?*]|[. ]$|^(CON|PRN|AUX|NUL|(?:COM|LPT)[0-9\u00b9\u00b2\u00b3])(?:\.|$)') {
                throw 'Portable ZIP contains an unsafe path'
            }
            $prefix = if ($prefix) { "$prefix/$part" } else { $part }
            $kind = if (-not $directory -and $index -eq $parts.Count - 1) { 'file' } else { 'dir' }
            $canonical = "$kind $prefix"
            if ($kinds.ContainsKey($prefix) -and $kinds[$prefix] -cne $canonical) { throw 'Portable ZIP contains conflicting paths' }
            $kinds[$prefix] = $canonical
        }
        $type = ($entry.ExternalAttributes -shr 16) -band 0xf000
        if ($type -notin @(0, 0x8000, 0x4000) -or ($entry.ExternalAttributes -band 0x400)) {
            throw 'Portable ZIP contains a link or special file'
        }
        if ($directory) {
            if ($entry.Length -ne 0 -or $type -eq 0x8000) { throw 'Portable ZIP contains a malformed directory' }
        } elseif ($entry.Length -le 0 -or $type -eq 0x4000) {
            throw 'Portable ZIP contains a malformed file'
        }
        $entries.Add([pscustomobject]@{ Entry = $entry; Path = $path; Directory = $directory })
    }
    return $entries.ToArray()
}

function Expand-VerifiedPackage($Package, [string]$Stage) {
    $opened = Open-VerifiedArchive $Package.Path $Package.ZipSHA256
    try {
        $entries = @(Get-ValidatedZipEntries $opened.Archive)
        $stageFull = [IO.Path]::GetFullPath($Stage).TrimEnd('\')
        $prefix = $stageFull + '\'
        foreach ($entry in $entries) {
            $relative = $entry.Path.Replace('/', '\')
            $target = [IO.Path]::GetFullPath((Join-Path $stageFull $relative))
            if (-not $target.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase)) {
                throw 'Portable ZIP path escapes the staging directory'
            }
            if ($entry.Directory) {
                Assert-NotReparsePoint $target 'Staging directory'
                [void][IO.Directory]::CreateDirectory($target)
                continue
            }
            $parent = Split-Path -Parent $target
            Assert-NotReparsePoint $parent 'Staging directory'
            [void][IO.Directory]::CreateDirectory($parent)
            Assert-NotReparsePoint $target 'Staging file'
            $input = $entry.Entry.Open()
            $output = $null
            try {
                $output = [IO.File]::Open($target, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
                $input.CopyTo($output)
            } finally {
                $input.Dispose()
                if ($null -ne $output) { $output.Dispose() }
            }
        }
    } finally {
        $opened.Archive.Dispose()
        $opened.Stream.Dispose()
    }
}

function Get-ExecutableVersion([string]$Executable) {
    $info = [Diagnostics.ProcessStartInfo]::new()
    $info.FileName = $Executable
    $info.Arguments = '--version'
    $info.WorkingDirectory = Split-Path -Parent $Executable
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    $process = [Diagnostics.Process]::new()
    $process.StartInfo = $info
    try {
        if (-not $process.Start()) { throw 'EXE did not start' }
        $stdoutTask = $process.StandardOutput.ReadToEndAsync()
        $stderrTask = $process.StandardError.ReadToEndAsync()
        if (-not $process.WaitForExit(30000)) {
            $process.Kill()
            throw 'EXE version check timed out'
        }
        $null = $stdoutTask.Wait(5000)
        $null = $stderrTask.Wait(5000)
        if ($process.ExitCode -ne 0) { throw 'EXE version check failed' }
        return $stdoutTask.Result.Trim()
    } finally {
        $process.Dispose()
    }
}

function New-InitialState([string]$Root) {
    return [pscustomobject]@{
        Schema = $script:SchemaVersion
        InstallId = [guid]::NewGuid().ToString('D')
        RootDigest = Get-PathDigest $Root
        ActiveVersion = ''
        Versions = @()
        History = @()
    }
}

function Find-VersionRecord($State, [string]$Version) {
    foreach ($record in @($State.Versions)) {
        if ([string]$record.Version -ceq $Version) { return $record }
    }
    return $null
}

function Set-ActiveVersion($State, [string]$Version) {
    $old = [string]$State.ActiveVersion
    $history = [Collections.Generic.List[string]]::new()
    foreach ($prior in @($State.History)) { $history.Add([string]$prior) }
    if ($old -and $old -cne $Version) { $history.Add($old) }
    $State.History = @($history.ToArray() | Select-Object -Last 50)
    $State.ActiveVersion = $Version
}

function Remove-DirectorySafely([string]$Directory) {
    $root = (Get-InstallLocations).Root
    $resolved = [IO.Path]::GetFullPath($Directory).TrimEnd('\')
    if (-not $resolved.StartsWith($root + '\', [StringComparison]::OrdinalIgnoreCase)) {
        throw 'Removal target is outside the managed install directory'
    }
    Assert-NotReparsePoint $Directory 'Managed directory'
    foreach ($item in (Get-ChildItem -LiteralPath $Directory -Force)) {
        Assert-NotReparsePoint $item.FullName 'Managed entry'
        if ($item.PSIsContainer) {
            Remove-DirectorySafely $item.FullName
        } else {
            [IO.File]::Delete($item.FullName)
        }
    }
    [IO.Directory]::Delete($Directory, $false)
}

function Install-OrUpgrade($Locations, $State, [string]$Operation, [string]$PackagePath, [string]$ExpectedHash) {
    if ($Operation -eq 'Upgrade' -and $null -eq $State) {
        throw 'Upgrade requires an already installed active version'
    }
    $package = Get-VerifiedPackage $PackagePath $ExpectedHash
    if ($null -eq $State) { $State = New-InitialState $Locations.Root }
    $existing = Find-VersionRecord $State $package.Version
    if ($null -ne $existing) {
        if ($existing.ZipSHA256 -cne $package.ZipSHA256 -or $existing.ExeSHA256 -cne $package.ExeSHA256) {
            throw 'That version is already installed with different package bytes'
        }
        if ([string]$State.ActiveVersion -cne $package.Version) {
            Set-ActiveVersion $State $package.Version
            Write-State $Locations.State $State
        }
        return $State
    }

    $newRoot = $false
    $stage = Join-Path $Locations.Versions ('.staging-' + [guid]::NewGuid().ToString('N'))
    $destination = Join-Path $Locations.Versions $package.Version
    $moved = $false
    try {
        if (-not (Test-Path -LiteralPath $Locations.Root -PathType Container)) {
            [void][IO.Directory]::CreateDirectory($Locations.Programs)
            Assert-DirectoryOrMissing $Locations.Root 'HarborDock install directory'
            # Do not silently adopt a directory that appeared during verification.
            [void](New-Item -Path $Locations.Programs -Name 'HarborDock' -ItemType Directory -ErrorAction Stop)
            $newRoot = $true
            [void][IO.Directory]::CreateDirectory($Locations.Versions)
        }
        Assert-NotReparsePoint $Locations.Versions 'Installed versions directory'
        Assert-NotReparsePoint $destination 'Version destination'
        if ($null -ne (Get-PathAttributes $destination)) { throw 'An unowned directory already uses the requested version name' }
        [void][IO.Directory]::CreateDirectory($stage)
        Expand-VerifiedPackage $package $stage
        $exe = Join-Path $stage 'HarborDock.exe'
        if (-not (Test-Path -LiteralPath $exe -PathType Leaf) -or (Get-Sha256 $exe) -cne $package.ExeSHA256) {
            throw 'Extracted executable does not match the verified portable ZIP'
        }
        if ((Get-ExecutableVersion $exe) -cne $package.Title) {
            throw 'Extracted executable version does not match portable metadata'
        }
        $tree = @(Get-TreeSnapshot $stage)
        [IO.Directory]::Move($stage, $destination)
        $moved = $true
        $record = [pscustomobject]@{
            Version = $package.Version
            ZipSHA256 = $package.ZipSHA256
            ExeSHA256 = $package.ExeSHA256
            Entries = $tree
        }
        $State.Versions = @(@($State.Versions) + @($record))
        Set-ActiveVersion $State $package.Version
        Write-State $Locations.State $State
    } catch {
        if (Test-Path -LiteralPath $stage -PathType Container) { Remove-DirectorySafely $stage }
        if ($moved -and (Test-Path -LiteralPath $destination -PathType Container)) {
            Remove-DirectorySafely $destination
        }
        if ($newRoot) {
            if (Test-Path -LiteralPath $Locations.Versions -PathType Container) {
                [IO.Directory]::Delete($Locations.Versions, $false)
            }
            if (Test-Path -LiteralPath $Locations.State -PathType Leaf) {
                [IO.File]::Delete($Locations.State)
            }
            [IO.Directory]::Delete($Locations.Root, $false)
        }
        throw
    }
    return $State
}

function Invoke-Installer {
    if ($VersionOnly -and $Action -cne 'Launch') { throw 'VersionOnly is valid only with Launch' }
    if ($Action -notin @('Install', 'Upgrade') -and ($ZipPath -or $ExpectedSHA256)) {
        throw 'Portable ZIP arguments are valid only with Install or Upgrade'
    }
    $locations = Get-InstallLocations
    $mutex = Enter-InstallMutex $locations.Local
    try {
        $state = Assert-OwnedRoot $locations
        switch ($Action) {
            { $_ -in @('Install', 'Upgrade') } {
                $state = Install-OrUpgrade $locations $state $Action $ZipPath $ExpectedSHA256
                break
            }
            'Status' {
                if ($null -eq $state) {
                    return [pscustomobject]@{ Action = 'Status'; ActiveVersion = ''; InstalledVersions = @() }
                }
                $versions = @($state.Versions | ForEach-Object { [string]$_.Version })
                return [pscustomobject]@{ Action = 'Status'; ActiveVersion = [string]$state.ActiveVersion; InstalledVersions = $versions }
            }
            'Launch' {
                if ($null -eq $state) { throw 'No active HarborDock version is installed' }
                $exe = Join-Path (Join-Path $locations.Versions $state.ActiveVersion) 'HarborDock.exe'
                if ($VersionOnly) {
                    $title = Get-ExecutableVersion $exe
                    if ($title -cne ('HarborDesk Dock ' + $state.ActiveVersion)) { throw 'Installed EXE version mismatch' }
                    return [pscustomobject]@{ Action = 'Launch'; ActiveVersion = $state.ActiveVersion; Version = $title }
                }
                $process = Start-Process -FilePath $exe -PassThru
                return [pscustomobject]@{ Action = 'Launch'; ActiveVersion = [string]$state.ActiveVersion; ProcessId = $process.Id }
            }
            'Rollback' {
                if ($null -eq $state -or @($state.History).Count -eq 0) { throw 'No earlier active version is available for rollback' }
                $history = [Collections.Generic.List[string]]::new()
                foreach ($prior in @($state.History)) { $history.Add([string]$prior) }
                $target = $history[$history.Count - 1]
                $history.RemoveAt($history.Count - 1)
                $current = [string]$state.ActiveVersion
                if ($current) { $history.Add($current) }
                $state.History = @($history.ToArray() | Select-Object -Last 50)
                $state.ActiveVersion = $target
                Write-State $locations.State $state
                break
            }
            'Uninstall' {
                if ($null -eq $state) { return [pscustomobject]@{ Action = 'Uninstall'; Removed = $false } }
                foreach ($record in @($state.Versions)) {
                    $directory = Join-Path $locations.Versions ([string]$record.Version)
                    Remove-DirectorySafely $directory
                }
                [IO.Directory]::Delete($locations.Versions, $false)
                [IO.File]::Delete($locations.State)
                [IO.Directory]::Delete($locations.Root, $false)
                return [pscustomobject]@{ Action = 'Uninstall'; Removed = $true }
            }
        }
        return [pscustomobject]@{
            Action = $Action
            ActiveVersion = [string]$state.ActiveVersion
            InstalledVersions = @($state.Versions | ForEach-Object { [string]$_.Version })
        }
    } finally {
        if ($null -ne $mutex) {
            $mutex.ReleaseMutex()
            $mutex.Dispose()
        }
    }
}

try {
    $result = Invoke-Installer
    $result | ConvertTo-Json -Depth 8 -Compress
} catch {
    [Console]::Error.WriteLine('ERROR: ' + $_.Exception.Message)
    exit 1
}
